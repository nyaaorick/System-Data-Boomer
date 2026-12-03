//! Only scan handles can authorize cleanup. The session owns both the scan
//! identities and the single-use reviews, and expires them together.
use crate::location::{open_parent, Identity, Object, Stamp, DIRECTORY};
use crate::*;
use rustix::fd::OwnedFd;
use rustix::fs::{fstat, openat, statat, AtFlags, FileType, Mode, Stat};
use std::os::unix::ffi::OsStrExt;

// Catalog names are ASCII. Treat case variants conservatively on both
// case-sensitive and case-insensitive volumes.
fn within(path: &Path, base: &Path) -> bool {
    path.ancestors().any(|p| {
        p.as_os_str()
            .as_bytes()
            .eq_ignore_ascii_case(base.as_os_str().as_bytes())
    })
}

fn intersects(a: &Path, b: &Path) -> bool {
    within(a, b) || within(b, a)
}

fn open_trash(context: &CleanerContext) -> Result<(OwnedFd, Vec<Object>), String> {
    let path = &context.trash;
    if within(&context.user_home, path)
        || within(&context.system_root, path)
        || intersects(path, &context.log_dir)
        || CATALOG
            .iter()
            .filter(|t| t.id != "trash")
            .flat_map(|t| t.paths)
            .any(|p| intersects(path, &scan::resolve(context, p)))
    {
        return Err("Unsafe Trash location.".into());
    }
    let (parent, mut lineage) = open_parent(path).map_err(|e| e.to_string())?;
    let dir = openat(
        &parent,
        path.file_name().ok_or("Invalid Trash directory.")?,
        DIRECTORY,
        Mode::empty(),
    )
    .map_err(|e| e.to_string())?;
    lineage.push(Object::from(&fstat(&dir).map_err(|e| e.to_string())?));
    Ok((dir, lineage))
}

impl CleanerSession {
    fn policy(&self, c: &Candidate, mode: CleanupMode) -> Result<&'static CatalogTarget, String> {
        let t = CATALOG
            .iter()
            .find(|t| t.id == c.catalog_id)
            .ok_or("Unknown catalog entry.")?;
        if t.tier == Risk::Never
            || t.requires_root
            || t.snapshots
            || c.eligibility != Eligibility::Eligible
        {
            return Err(c.reason.clone());
        }
        let path = &c.display_path;
        let root = match (c.kind, c.parent) {
            (CandidateKind::CatalogTarget, None) => path,
            (CandidateKind::DeveloperArtifact, Some(id)) => {
                let parent = self.candidate(id).ok_or("Unknown artifact root.")?;
                let relative = path
                    .strip_prefix(&parent.display_path)
                    .map_err(|_| "Invalid artifact path.")?;
                if parent.catalog_id != t.id || developer::artifact_reason(t.id, relative).is_none()
                {
                    return Err("Unrecognized developer artifact.".into());
                }
                &parent.display_path
            }
            (CandidateKind::Child, Some(id)) => {
                let parent = self.candidate(id).ok_or("Unknown parent.")?;
                if parent.catalog_id != t.id || path.parent() != Some(&parent.display_path) {
                    return Err("Invalid catalog parent.".into());
                }
                &parent.display_path
            }
            _ => return Err("Unsupported cleanup selection.".into()),
        };
        if !t
            .paths
            .iter()
            .any(|p| scan::resolve(&self.context, p) == *root)
            || within(&self.context.user_home, root)
            || within(&self.context.system_root, root)
            || root.components().count() < 3
            || intersects(path, &self.context.log_dir)
            || (mode == CleanupMode::Trash && intersects(path, &self.context.trash))
        {
            return Err("Unsafe cleanup location.".into());
        }
        if t.excludes.iter().any(|ex| intersects(path, &root.join(ex)))
            || CATALOG.iter().any(|other| {
                other.paths.iter().any(|p| {
                    let location = scan::resolve(&self.context, p);
                    if other.id == t.id && location == *root {
                        return false;
                    }
                    within(&location, path)
                        || ((other.tier == Risk::Never
                            || other.requires_root
                            || other.group == "developer")
                            && within(path, &location))
                        || (other.id != t.id && location == *root)
                })
            })
        {
            return Err("Selection includes a separate catalog entry.".into());
        }
        Ok(t)
    }

    fn checked_entry(&self, c: &Candidate) -> Result<(OwnedFd, Stat), String> {
        let path = &c.display_path;
        let name = path.file_name().ok_or("Missing file name.")?;
        let (parent, parents) = open_parent(path).map_err(|e| e.to_string())?;
        let stat = statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| e.to_string())?;
        let kind = FileType::from_raw_mode(stat.st_mode);
        if !(kind == FileType::Directory
            || (c.kind == CandidateKind::Child && kind == FileType::RegularFile))
            || stat.st_dev != fstat(&parent).map_err(|e| e.to_string())?.st_dev
        {
            return Err("Unsupported entry type or mount point.".into());
        }
        if self.identities.get(&c.id)
            != Some(&Identity {
                parents,
                entry: Stamp::from(&stat),
            })
        {
            return Err("The entry or an ancestor changed since the scan.".into());
        }
        Ok((parent, stat))
    }

    /// Validate the entire selection before issuing a review. Read the mode,
    /// ordered targets and required responses with `approval`.
    pub fn preview(&mut self, ids: &[CandidateId], mode: CleanupMode) -> Result<PreviewId, String> {
        if ids.is_empty() {
            return Err("Select at least one entry.".into());
        }
        let mut required = BTreeMap::new();
        let mut reviewed: Vec<&Identity> = Vec::new();
        for &id in ids {
            let c = self.candidate(id).ok_or("Unknown or expired selection.")?;
            let target = self.policy(c, mode)?;
            self.checked_entry(c)?;
            let identity = &self.identities[&id];
            let object = identity.entry.object;
            if reviewed.iter().any(|prior| {
                prior.entry.object == object
                    || prior.parents.contains(&object)
                    || identity.parents.contains(&prior.entry.object)
            }) {
                return Err("Selected entries overlap.".into());
            }
            reviewed.push(identity);
            let response = match (target.tier, mode) {
                (Risk::Caution, CleanupMode::Permanent) => {
                    Confirmation::TypedName(target.label.into())
                }
                (Risk::Safe, CleanupMode::Trash) => continue,
                _ => Confirmation::Acknowledge,
            };
            required.insert(id, response);
        }
        let trash_identity = match mode {
            CleanupMode::Trash => Some(open_trash(&self.context)?.1),
            CleanupMode::Permanent => None,
        };
        let id = loop {
            let id = PreviewId(getrandom::u64().map_err(|err| err.to_string())?);
            if !self.approvals.contains_key(&id) {
                break id;
            }
        };
        self.approvals.insert(
            id,
            Approval {
                targets: ids.to_vec(),
                mode,
                required,
                trash_identity,
            },
        );
        Ok(id)
    }

    /// Consume one preview, even on a confirmation mismatch. Once confirmed,
    /// a refused or failed entry does not prevent independent entries running.
    pub fn execute(
        &mut self,
        id: PreviewId,
        confirmations: &BTreeMap<CandidateId, Confirmation>,
    ) -> Result<Vec<TargetOutcome>, String> {
        let review = self
            .approvals
            .remove(&id)
            .ok_or("Unknown or expired preview.")?;
        if &review.required != confirmations {
            return Err("The confirmations do not match this preview.".into());
        }
        let trash = if let Some(expected) = review.trash_identity {
            let (dir, current) = open_trash(&self.context)?;
            if current != expected {
                return Err("Trash changed since the preview.".into());
            }
            Some(dir)
        } else {
            None
        };
        let mut log = action_log::open_log(&self.context);
        let mut outcomes = Vec::with_capacity(review.targets.len());
        for target in review.targets {
            let c = &self.scan_index[&target];
            let entry = self
                .policy(c, review.mode)
                .and_then(|_| self.checked_entry(c));
            let result = match entry {
                Ok((parent, stat)) => remove::apply(
                    &parent,
                    c.display_path.file_name().expect("validated entry name"),
                    &stat,
                    c.kind == CandidateKind::CatalogTarget,
                    review.mode,
                    trash.as_ref(),
                    &self.context.log_dir,
                ),
                Err(reason) => CleanupResult::Refused { reason },
            };
            let log_error = match &mut log {
                Ok(file) => action_log::record(file, c, review.mode, &result)
                    .err()
                    .map(|err| err.to_string()),
                Err(err) => Some(err.to_string()),
            };
            outcomes.push(TargetOutcome {
                target,
                result,
                log_error,
            });
        }
        Ok(outcomes)
    }
}
