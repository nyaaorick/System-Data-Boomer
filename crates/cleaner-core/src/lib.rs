//! Shared state for a native cleaner session.

mod catalog;
pub use catalog::{CatalogTarget, CATALOG};
#[cfg(unix)]
mod action_log;
#[cfg(unix)]
mod cleanup;
#[cfg(unix)]
mod developer;
#[cfg(unix)]
mod location;
#[cfg(unix)]
mod remove;
#[cfg(unix)]
mod scan;
#[cfg(unix)]
pub use scan::{Snapshot, TargetScan};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Paths supplied by the native host before starting a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanerContext {
    pub user_home: PathBuf,
    pub trash: PathBuf,
    pub log_dir: PathBuf,
    /// Base for machine-wide catalog paths such as `private/var/vm`.
    pub system_root: PathBuf,
}

impl CleanerContext {
    /// Use the launching user's home captured before administrator authorization.
    pub fn macos(user_home: &Path) -> Self {
        Self {
            user_home: user_home.to_owned(),
            trash: user_home.join(".Trash"),
            log_dir: user_home.join("Library/Logs/System Data Boomer"),
            system_root: PathBuf::from("/"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CandidateId(u64);

impl CandidateId {
    /// Numeric handle for native clients to round-trip within a session.
    pub fn value(self) -> u64 {
        self.0
    }

    pub fn from_value(value: u64) -> Self {
        Self(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PreviewId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    CatalogTarget,
    Child,
    DeveloperArtifact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    Safe,
    Caution,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eligibility {
    Eligible,
    Ineligible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessStatus {
    Readable,
    Partial,
    Missing,
    NeedsAccess,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: CandidateId,
    pub kind: CandidateKind,
    pub catalog_id: &'static str,
    /// The exact catalog root containing this child or developer artifact.
    pub parent: Option<CandidateId>,
    pub display_path: PathBuf,
    pub risk: Risk,
    pub eligibility: Eligibility,
    pub reason: String,
    /// None when the scan could not estimate the size.
    pub estimated_bytes: Option<u64>,
    pub access: AccessStatus,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CleanupMode {
    #[default]
    Trash,
    Permanent,
}

/// A response to the risk prompt for one selected candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmation {
    Acknowledge,
    TypedName(String),
}

impl PreviewId {
    pub fn value(self) -> u64 {
        self.0
    }
    pub fn from_value(value: u64) -> Self {
        Self(value)
    }
}

/// The exact selection and mode reviewed together.
#[derive(Debug, PartialEq, Eq)]
pub struct Approval {
    pub targets: Vec<CandidateId>,
    pub mode: CleanupMode,
    pub required: BTreeMap<CandidateId, Confirmation>,
    #[cfg(unix)]
    trash_identity: Option<Vec<location::Object>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TargetOutcome {
    pub target: CandidateId,
    pub result: CleanupResult,
    /// A log write failed after the filesystem outcome was known.
    pub log_error: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CleanupResult {
    Completed {
        processed_bytes: u64,
    },
    Partial {
        processed_bytes: u64,
        skipped: usize,
        reason: String,
    },
    Refused {
        reason: String,
    },
    Failed {
        reason: String,
    },
}

/// Owns the current scan and the selections approved against it.
pub struct CleanerSession {
    context: CleanerContext,
    scan_index: BTreeMap<CandidateId, Candidate>,
    approvals: BTreeMap<PreviewId, Approval>,
    #[cfg(unix)]
    identities: BTreeMap<CandidateId, location::Identity>,
}

impl CleanerSession {
    pub fn new(context: CleanerContext) -> Self {
        Self {
            context,
            scan_index: BTreeMap::new(),
            approvals: BTreeMap::new(),
            #[cfg(unix)]
            identities: BTreeMap::new(),
        }
    }

    pub fn context(&self) -> &CleanerContext {
        &self.context
    }

    pub fn candidates(&self) -> impl ExactSizeIterator<Item = &Candidate> {
        self.scan_index.values()
    }

    pub fn candidate(&self, id: CandidateId) -> Option<&Candidate> {
        self.scan_index.get(&id)
    }

    pub fn approval(&self, id: PreviewId) -> Option<&Approval> {
        self.approvals.get(&id)
    }

    /// Invalidate reviewed selections whenever a new scan starts.
    pub fn clear_scan(&mut self) {
        self.approvals.clear();
        #[cfg(unix)]
        self.identities.clear();
        self.scan_index.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_and_candidates_belong_to_one_scan_in_one_session() {
        let context = CleanerContext::macos(Path::new("/Users/example"));
        let mut session = CleanerSession::new(context.clone());
        let other = CleanerSession::new(context);
        let candidate = CandidateId(1);
        let preview = PreviewId(2);
        session.scan_index.insert(
            candidate,
            Candidate {
                id: candidate,
                kind: CandidateKind::CatalogTarget,
                catalog_id: "user-caches",
                parent: None,
                display_path: session.context.user_home.join("Library/Caches"),
                risk: Risk::Safe,
                eligibility: Eligibility::Eligible,
                reason: "Applications rebuild these caches.".into(),
                estimated_bytes: Some(128),
                access: AccessStatus::Readable,
            },
        );
        session.approvals.insert(
            preview,
            Approval {
                targets: vec![candidate],
                mode: CleanupMode::default(),
                required: BTreeMap::new(),
                #[cfg(unix)]
                trash_identity: None,
            },
        );

        assert_eq!(
            session.candidate(candidate).unwrap().estimated_bytes,
            Some(128)
        );
        assert_eq!(session.approval(preview).unwrap().mode, CleanupMode::Trash);
        assert!(other.candidate(candidate).is_none());
        assert!(other.approval(preview).is_none());

        session.clear_scan();
        assert!(session.candidate(candidate).is_none());
        assert!(session.approval(preview).is_none());
    }
}
