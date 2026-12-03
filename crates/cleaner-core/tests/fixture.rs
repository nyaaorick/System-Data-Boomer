mod common;

use cleaner_core::CleanerSession;
use common::Fixture;
use std::{fs, io};
use tempfile::tempdir;

#[test]
fn redirected_roots_and_teardown_preserve_outside_sentinel() -> io::Result<()> {
    let parent = tempdir()?;
    let sentinel = parent.path().join("sentinel");
    fs::write(&sentinel, b"keep")?;

    let fixture = Fixture::new_in(parent.path())?;
    let sandbox = fixture.sandbox.path().to_owned();
    let session = CleanerSession::new(fixture.context.clone());
    let context = session.context();
    for root in [
        &context.user_home,
        &context.trash,
        &context.log_dir,
        &context.system_root,
    ] {
        assert!(root.canonicalize()?.starts_with(sandbox.canonicalize()?));
        fs::write(root.join("sample"), b"fixture data")?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(parent.path(), context.user_home.join("outside"))?;

    fixture.sandbox.close()?;
    assert!(!sandbox.exists());
    assert_eq!(fs::read(sentinel)?, b"keep");
    Ok(())
}
