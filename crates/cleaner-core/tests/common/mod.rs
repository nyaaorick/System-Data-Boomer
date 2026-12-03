use cleaner_core::CleanerContext;
use std::{fs, io, path::Path};
use tempfile::TempDir;

/// Every session root lives under one disposable directory.
pub struct Fixture {
    pub sandbox: TempDir,
    pub context: CleanerContext,
}

impl Fixture {
    pub fn new_in(parent: &Path) -> io::Result<Self> {
        let sandbox = TempDir::new_in(parent.canonicalize()?)?;
        let context = CleanerContext {
            user_home: sandbox.path().join("home"),
            trash: sandbox.path().join("trash"),
            log_dir: sandbox.path().join("logs"),
            system_root: sandbox.path().join("system"),
        };
        for root in [
            &context.user_home,
            &context.trash,
            &context.log_dir,
            &context.system_root,
        ] {
            fs::create_dir(root)?;
        }
        Ok(Self { sandbox, context })
    }
}
