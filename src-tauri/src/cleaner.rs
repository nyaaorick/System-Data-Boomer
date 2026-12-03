//! Translate native session records into local webview messages. Handles use
//! decimal strings because a preview can exceed JavaScript's integer precision.
use cleaner_core::{
    AccessStatus, Candidate, CandidateId, CandidateKind, CleanerSession, CleanupMode,
    CleanupResult, Confirmation, Eligibility, PreviewId, Risk, TargetOutcome, CATALOG,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize)]
pub struct Finding {
    id: String,
    parent: Option<String>,
    kind: &'static str,
    label: String,
    path: String,
    bytes: Option<u64>,
    risk: &'static str,
    eligible: bool,
    reason: String,
    access: &'static str,
    consequence: &'static str,
    command: Option<&'static str>,
}

fn access_label(access: AccessStatus) -> &'static str {
    match access {
        AccessStatus::Readable => "readable",
        AccessStatus::Partial => "partial",
        AccessStatus::Missing => "missing",
        AccessStatus::NeedsAccess => "needsAccess",
        AccessStatus::Failed => "failed",
    }
}

impl From<&Candidate> for Finding {
    fn from(c: &Candidate) -> Self {
        let target = CATALOG.iter().find(|t| t.id == c.catalog_id);
        let name = c
            .display_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let label = match (c.kind, target) {
            (CandidateKind::CatalogTarget, Some(t)) => t.label.to_owned(),
            _ => name.into_owned(),
        };
        Self {
            id: c.id.value().to_string(),
            parent: c.parent.map(|p| p.value().to_string()),
            kind: match c.kind {
                CandidateKind::CatalogTarget => "catalogTarget",
                CandidateKind::Child => "child",
                CandidateKind::DeveloperArtifact => "developerArtifact",
            },
            label,
            path: c.display_path.to_string_lossy().into_owned(),
            bytes: c.estimated_bytes,
            risk: match c.risk {
                Risk::Safe => "safe",
                Risk::Caution => "caution",
                Risk::Never => "never",
            },
            eligible: c.eligibility == Eligibility::Eligible,
            reason: c.reason.clone(),
            access: access_label(c.access),
            consequence: target.map_or("", |t| t.if_deleted),
            command: target.and_then(|t| t.reclaim_cmd),
        }
    }
}

pub fn scan(core: &mut CleanerSession) -> Vec<Finding> {
    let rows = core.scan();
    let mut findings: Vec<_> = core.candidates().map(Finding::from).collect();
    // APFS snapshots are observations and have no cleanup handles in the core.
    for row in rows.into_iter().filter(|row| row.target.snapshots) {
        let reason = if row.snapshots.is_empty() {
            match row.access {
                AccessStatus::Readable => "No local snapshots found.",
                _ => "The local snapshot list is unavailable or incomplete.",
            }
            .to_owned()
        } else {
            row.snapshots
                .iter()
                .map(|s| format!("{} ({})", s.name, s.volume))
                .collect::<Vec<_>>()
                .join("\n")
        };
        findings.push(Finding {
            id: row.target.id.into(),
            parent: None,
            kind: "catalogTarget",
            label: row.target.label.into(),
            path: "/".into(),
            bytes: row.estimated_bytes,
            risk: "never",
            eligible: false,
            reason,
            access: access_label(row.access),
            consequence: row.target.if_deleted,
            command: row.target.reclaim_cmd,
        });
    }
    findings
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Trash,
    Permanent,
}

pub type Responses = BTreeMap<String, Option<String>>;

#[derive(Serialize)]
pub struct Review {
    id: String,
    targets: Vec<String>,
    mode: Mode,
    required: Responses,
}

fn candidate_id(id: &str) -> Result<CandidateId, String> {
    id.parse()
        .map(CandidateId::from_value)
        .map_err(|_| "Invalid candidate handle.".into())
}

pub fn preview(core: &mut CleanerSession, ids: Vec<String>, mode: Mode) -> Result<Review, String> {
    let targets = ids
        .iter()
        .map(|id| candidate_id(id))
        .collect::<Result<Vec<_>, _>>()?;
    let id = core.preview(
        &targets,
        match mode {
            Mode::Trash => CleanupMode::Trash,
            Mode::Permanent => CleanupMode::Permanent,
        },
    )?;
    let approval = core.approval(id).ok_or("The preview expired.")?;
    Ok(Review {
        id: id.value().to_string(),
        targets: approval
            .targets
            .iter()
            .map(|t| t.value().to_string())
            .collect(),
        mode,
        required: approval
            .required
            .iter()
            .map(|(id, confirmation)| {
                let name = match confirmation {
                    Confirmation::Acknowledge => None,
                    Confirmation::TypedName(name) => Some(name.clone()),
                };
                (id.value().to_string(), name)
            })
            .collect(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    id: String,
    status: &'static str,
    bytes: u64,
    skipped: usize,
    reason: String,
    log_error: Option<String>,
}

impl From<TargetOutcome> for Outcome {
    fn from(outcome: TargetOutcome) -> Self {
        let (status, bytes, skipped, reason) = match outcome.result {
            CleanupResult::Completed { processed_bytes } => {
                ("completed", processed_bytes, 0, String::new())
            }
            CleanupResult::Partial {
                processed_bytes,
                skipped,
                reason,
            } => ("partial", processed_bytes, skipped, reason),
            CleanupResult::Refused { reason } => ("refused", 0, 0, reason),
            CleanupResult::Failed { reason } => ("failed", 0, 0, reason),
        };
        Self {
            id: outcome.target.value().to_string(),
            status,
            bytes,
            skipped,
            reason,
            log_error: outcome.log_error,
        }
    }
}

pub fn execute(
    core: &mut CleanerSession,
    id: String,
    responses: Responses,
) -> Result<Vec<Outcome>, String> {
    let id = PreviewId::from_value(id.parse().map_err(|_| "Invalid preview handle.")?);
    let confirmations = responses
        .into_iter()
        .map(|(id, name)| {
            Ok((
                candidate_id(&id)?,
                name.map_or(Confirmation::Acknowledge, Confirmation::TypedName),
            ))
        })
        .collect::<Result<_, String>>()?;
    Ok(core
        .execute(id, &confirmations)?
        .into_iter()
        .map(Outcome::from)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cleaner_core::CleanerContext;
    use std::fs;

    #[test]
    fn review_and_execute_round_trip_handles_and_confirmations() {
        let sandbox = tempfile::tempdir().unwrap();
        let base = sandbox.path().canonicalize().unwrap();
        let mut context = CleanerContext::macos(&base.join("home"));
        context.system_root = base.join("system");
        let models = context.user_home.join(".ollama");
        fs::create_dir_all(&models).unwrap();
        fs::create_dir_all(&context.trash).unwrap();
        fs::write(models.join("sample"), b"fixture").unwrap();
        let mut core = CleanerSession::new(context);
        let findings = scan(&mut core);
        let item = findings
            .iter()
            .find(|f| f.path == models.to_string_lossy())
            .unwrap();
        assert!(item.eligible);
        assert_eq!(item.risk, "caution");
        let ids = vec![item.id.clone()];

        let permanent = preview(&mut core, ids.clone(), Mode::Permanent).unwrap();
        assert_eq!(
            permanent.required[&item.id].as_deref(),
            Some(item.label.as_str())
        );
        assert!(execute(&mut core, permanent.id, Responses::new()).is_err());
        assert!(models.join("sample").exists());

        let review = preview(&mut core, ids.clone(), Mode::Trash).unwrap();
        assert_eq!(review.targets, ids);
        assert_eq!(review.required[&item.id], None);
        let outcomes = execute(&mut core, review.id.clone(), review.required).unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].id, item.id);
        assert_eq!(outcomes[0].status, "completed");
        assert!(outcomes[0].log_error.is_none());
        assert!(!models.join("sample").exists());
        assert!(execute(&mut core, review.id, Responses::new()).is_err());
    }
}
