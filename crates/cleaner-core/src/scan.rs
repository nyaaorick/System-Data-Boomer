//! Read-only catalog measurement. All traversal below a context root is
//! relative to an open directory and refuses to open symlinks.
use crate::location::{open_parent, Identity, Stamp, DIRECTORY};
use crate::*;
use rustix::fd::OwnedFd;
use rustix::fs::{fstat, openat, statat, AtFlags, Dir, FileType, Mode};
use rustix::io::Errno;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

const CHILD_LIMIT: usize = 20;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub struct TargetScan {
    pub target: &'static CatalogTarget,
    pub scanned_at: SystemTime,
    pub estimated_bytes: Option<u64>,
    pub access: AccessStatus,
    pub roots: Vec<CandidateId>,
    /// Largest direct children and attributed developer artifacts across all roots.
    pub children: Vec<CandidateId>,
    pub child_count: usize,
    pub snapshots: Vec<Snapshot>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub name: String,
    pub volume: &'static str,
}

#[derive(Clone, Copy)]
struct Measurement {
    bytes: Option<u64>,
    access: AccessStatus,
}

impl Measurement {
    fn known(bytes: u64) -> Self {
        Self {
            bytes: Some(bytes),
            access: AccessStatus::Readable,
        }
    }

    fn error(err: Errno) -> Self {
        let access = match err {
            Errno::NOENT => AccessStatus::Missing,
            Errno::ACCESS | Errno::PERM => AccessStatus::NeedsAccess,
            _ => AccessStatus::Failed,
        };
        Self {
            bytes: (access == AccessStatus::Missing).then_some(0),
            access,
        }
    }

    /// A missing catalog root is an observed zero. A vanished descendant
    /// during enumeration leaves its parent's measurement incomplete.
    fn add_descendant(&mut self, child: Self) {
        self.bytes = Some(self.bytes.unwrap_or(0) + child.bytes.unwrap_or(0));
        if child.access != AccessStatus::Readable {
            self.access = AccessStatus::Partial;
        }
    }
}

fn summarize(roots: impl Iterator<Item = Measurement>) -> Measurement {
    let mut total = 0;
    let mut measured = false;
    let mut error = None;
    for root in roots {
        if root.access == AccessStatus::Missing {
            continue;
        }
        if let Some(bytes) = root.bytes {
            total += bytes;
            measured = true;
        }
        if root.access != AccessStatus::Readable {
            error = Some(root.access);
        }
    }
    match (measured, error) {
        (true, None) => Measurement::known(total),
        (true, Some(_)) => Measurement {
            bytes: Some(total),
            access: AccessStatus::Partial,
        },
        (false, Some(access)) => Measurement {
            bytes: None,
            access,
        },
        (false, None) => Measurement::error(Errno::NOENT),
    }
}

pub(crate) fn resolve(context: &CleanerContext, path: &str) -> PathBuf {
    if path == "~/.Trash" {
        context.trash.clone()
    } else if let Some(relative) = path.strip_prefix("~/") {
        context.user_home.join(relative)
    } else {
        context.system_root.join(path.trim_start_matches('/'))
    }
}

struct Walker {
    catalog_roots: HashSet<PathBuf>,
    hard_links: HashSet<(u64, u64)>,
}

struct Child {
    stamp: Option<Stamp>,
    path: PathBuf,
    measurement: Measurement,
    linked: bool,
    artifact: Option<&'static str>,
    ancestors: Vec<location::Object>,
}

struct Directory {
    object: location::Object,
    fd: OwnedFd,
    names: std::vec::IntoIter<OsString>,
}

struct Entry {
    item: Child,
    directory: Option<Directory>,
    device: u64,
}

impl Walker {
    fn inspect(
        &mut self,
        parent: &OwnedFd,
        path: &Path,
        device: Option<u64>,
    ) -> Result<Option<Entry>, Errno> {
        let name = path.file_name().ok_or(Errno::INVAL)?;
        let stat = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let dev = stat.st_dev as u64;
        if device.is_some_and(|d| d != dev) {
            return Ok(None);
        }
        let kind = FileType::from_raw_mode(stat.st_mode);
        let mut size = Measurement::known(stat.st_blocks as u64 * 512);
        if kind != FileType::Directory {
            if stat.st_nlink > 1 && !self.hard_links.insert((dev, stat.st_ino as u64)) {
                size.bytes = Some(0);
            }
            return Ok(Some(Entry {
                item: Child {
                    stamp: Some(Stamp::from(&stat)),
                    path: path.to_owned(),
                    measurement: size,
                    linked: kind == FileType::Symlink,
                    artifact: None,
                    ancestors: Vec::new(),
                },
                directory: None,
                device: dev,
            }));
        }
        let dir = openat(parent, name, DIRECTORY, Mode::empty())?;
        let opened = fstat(&dir)?;
        if opened.st_dev != stat.st_dev || opened.st_ino != stat.st_ino {
            return Err(Errno::AGAIN);
        }
        let mut names = Vec::new();
        for entry in Dir::read_from(&dir)? {
            match entry {
                Ok(entry) => {
                    let name = OsStr::from_bytes(entry.file_name().to_bytes());
                    if name != "." && name != ".." {
                        names.push(name.to_owned());
                    }
                }
                Err(_) => {
                    size.access = AccessStatus::Partial;
                    break;
                }
            }
        }
        // Consistent attribution when siblings contain links to the same inode.
        names.sort_unstable();
        Ok(Some(Entry {
            item: Child {
                stamp: Some(Stamp::from(&stat)),
                path: path.to_owned(),
                measurement: size,
                linked: false,
                artifact: None,
                ancestors: Vec::new(),
            },
            directory: Some(Directory {
                object: location::Object::from(&opened),
                fd: dir,
                names: names.into_iter(),
            }),
            device: dev,
        }))
    }

    fn measure(
        &mut self,
        parent: &OwnedFd,
        path: &Path,
        target: &CatalogTarget,
        breakdown: bool,
    ) -> Result<(Child, Vec<Child>), Errno> {
        let root = self
            .inspect(parent, path, None)?
            .expect("the root establishes its device");
        let mut total = root.item;
        let mut children: Vec<Child> = Vec::new();
        let mut stack = Vec::new();
        if let Some(dir) = root.directory {
            stack.push((path.to_owned(), dir, None::<usize>));
        }
        // Charge each entry to the root and at most one drill-down candidate.
        // An artifact owns its subtree even inside a larger mixed-use directory.
        // Keep traversal state on the heap for deeply nested cache directories.
        while !stack.is_empty() {
            let at_root = stack.len() == 1;
            let (parent_path, dir, owner) = stack.last_mut().unwrap();
            let Some(name) = dir.names.next() else {
                stack.pop();
                continue;
            };
            let child_path = parent_path.join(&name);
            if self.catalog_roots.contains(&child_path)
                || (at_root && target.excludes.iter().any(|ex| name == OsStr::new(ex)))
            {
                continue;
            }
            let (mut item, directory) = match self.inspect(&dir.fd, &child_path, Some(root.device))
            {
                Ok(Some(entry)) => (entry.item, entry.directory),
                Ok(None) => continue,
                Err(err) => (
                    Child {
                        stamp: None,
                        path: child_path.clone(),
                        measurement: Measurement::error(err),
                        linked: false,
                        artifact: None,
                        ancestors: Vec::new(),
                    },
                    None,
                ),
            };
            total.measurement.add_descendant(item.measurement);
            let mut owner = *owner;
            if target.group == "developer" && directory.is_some() {
                item.artifact =
                    developer::artifact_reason(target.id, child_path.strip_prefix(path).unwrap());
            }
            if (at_root && breakdown) || item.artifact.is_some() {
                item.ancestors
                    .extend(stack.iter().map(|(_, dir, _)| dir.object));
                owner = Some(children.len());
                children.push(item);
            } else if let Some(index) = owner {
                children[index].measurement.add_descendant(item.measurement);
            }
            if let Some(dir) = directory {
                stack.push((child_path, dir, owner));
            }
        }
        Ok((total, children))
    }
}

impl CleanerSession {
    /// Replace the session index and return all catalog rows in display order.
    /// Root totals include their drill-down children.
    pub fn scan(&mut self) -> Vec<TargetScan> {
        self.clear_scan();
        let mut walker = Walker {
            catalog_roots: CATALOG
                .iter()
                .flat_map(|t| t.paths)
                .map(|p| resolve(&self.context, p))
                .collect(),
            hard_links: HashSet::new(),
        };
        CATALOG
            .iter()
            .map(|target| self.scan_target(target, &mut walker))
            .collect()
    }

    fn scan_target(&mut self, target: &'static CatalogTarget, walker: &mut Walker) -> TargetScan {
        let mut row = TargetScan {
            target,
            scanned_at: SystemTime::now(),
            estimated_bytes: None,
            access: AccessStatus::Failed,
            roots: vec![],
            children: vec![],
            child_count: 0,
            snapshots: vec![],
        };
        if target.snapshots {
            (row.access, row.snapshots) = list_snapshots(&self.context);
            return row;
        }
        let mut children = Vec::new();
        let mut measurements = Vec::new();
        for raw in target.paths {
            let path = resolve(&self.context, raw);
            let nested = walker
                .catalog_roots
                .iter()
                .any(|p| p != &path && p.starts_with(&path));
            let per_child = nested || matches!(target.id, "group-containers" | "electron-caches");
            let mut lineage = Vec::new();
            let (item, direct) = open_parent(&path)
                .and_then(|(dir, parents)| {
                    lineage = parents;
                    walker.measure(
                        &dir,
                        &path,
                        target,
                        target.breakdown || per_child || target.group == "developer",
                    )
                })
                .unwrap_or_else(|err| {
                    (
                        Child {
                            stamp: None,
                            path,
                            measurement: Measurement::error(err),
                            linked: false,
                            artifact: None,
                            ancestors: Vec::new(),
                        },
                        Vec::new(),
                    )
                });
            let measurement = item.measurement;
            let root = self.index_candidate(target, None, item, per_child, &lineage);
            row.roots.push(root);
            measurements.push(measurement);
            children.extend(direct.into_iter().map(|child| (root, child)));
        }
        let total = summarize(measurements.into_iter());
        row.estimated_bytes = total.bytes;
        row.access = total.access;
        children.sort_unstable_by(|(_, a), (_, b)| {
            b.measurement
                .bytes
                .cmp(&a.measurement.bytes)
                .then_with(|| a.path.cmp(&b.path))
        });
        row.child_count = children.len();
        for (rank, (parent, child)) in children.into_iter().enumerate() {
            if rank >= CHILD_LIMIT && child.artifact.is_none() {
                continue;
            }
            let root = &self.identities[&parent];
            let mut lineage = root.parents.clone();
            lineage.extend_from_slice(&child.ancestors);
            row.children
                .push(self.index_candidate(target, Some(parent), child, false, &lineage));
        }
        row
    }

    fn index_candidate(
        &mut self,
        target: &CatalogTarget,
        parent: Option<CandidateId>,
        item: Child,
        per_child: bool,
        lineage: &[location::Object],
    ) -> CandidateId {
        let id = CandidateId(NEXT_ID.fetch_add(1, Ordering::Relaxed));
        let artifact = item.artifact;
        let reason = if target.tier == Risk::Never {
            Some("Protected catalog entry.")
        } else if target.requires_root {
            Some("Administrator access is for measurement only.")
        } else if item.linked {
            Some("Symbolic link.")
        } else if !matches!(
            item.measurement.access,
            AccessStatus::Readable | AccessStatus::Partial
        ) {
            Some("Path unavailable.")
        } else if target.group == "developer" && artifact.is_none() {
            Some("No rebuildable artifact identified at this path.")
        } else if artifact.is_some() && item.measurement.access != AccessStatus::Readable {
            Some("Cache contents could not be fully measured.")
        } else if per_child {
            Some("Review individual entries inside this directory.")
        } else {
            None
        };
        if let Some(entry) = item.stamp {
            self.identities.insert(
                id,
                Identity {
                    parents: lineage.to_vec(),
                    entry,
                },
            );
        }
        self.scan_index.insert(
            id,
            Candidate {
                id,
                catalog_id: target.id,
                parent,
                kind: if artifact.is_some() {
                    CandidateKind::DeveloperArtifact
                } else if parent.is_some() {
                    CandidateKind::Child
                } else {
                    CandidateKind::CatalogTarget
                },
                display_path: item.path,
                risk: target.tier,
                eligibility: if reason.is_some() {
                    Eligibility::Ineligible
                } else {
                    Eligibility::Eligible
                },
                reason: reason.or(artifact).unwrap_or(target.advice).to_owned(),
                estimated_bytes: item.measurement.bytes,
                access: item.measurement.access,
            },
        );
        id
    }
}

fn list_snapshots(context: &CleanerContext) -> (AccessStatus, Vec<Snapshot>) {
    if !cfg!(target_os = "macos") || context.system_root != Path::new("/") {
        return (AccessStatus::Failed, vec![]);
    }
    snapshot_volumes(|volume| {
        let output = std::process::Command::new("/usr/bin/tmutil")
            .args(["listlocalsnapshots", volume])
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    })
}

fn snapshot_volumes(mut list: impl FnMut(&str) -> Option<String>) -> (AccessStatus, Vec<Snapshot>) {
    let mut snapshots = Vec::new();
    let mut successful = 0;
    for volume in ["/", "/System/Volumes/Data"] {
        if let Some(output) = list(volume) {
            successful += 1;
            snapshots.extend(
                output
                    .lines()
                    .map(str::trim)
                    .filter(|name| name.starts_with("com.apple.TimeMachine"))
                    .map(|name| Snapshot {
                        volume,
                        name: name.to_owned(),
                    }),
            );
        }
    }
    let access = match successful {
        2 => AccessStatus::Readable,
        1 => AccessStatus::Partial,
        _ => AccessStatus::Failed,
    };
    (access, snapshots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_listing_distinguishes_empty_unavailable_and_partial() {
        let (status, entries) = snapshot_volumes(|volume| {
            (volume == "/").then(|| "Snapshots for /:\ncom.apple.TimeMachine.sample\n".into())
        });
        assert_eq!(status, AccessStatus::Partial);
        assert_eq!(
            entries,
            [Snapshot {
                name: "com.apple.TimeMachine.sample".into(),
                volume: "/"
            }]
        );
        assert_eq!(snapshot_volumes(|_| None), (AccessStatus::Failed, vec![]));
        assert_eq!(
            snapshot_volumes(|_| Some(String::new())),
            (AccessStatus::Readable, vec![])
        );
    }
}
