#![cfg(unix)]
mod common;

use cleaner_core::{AccessStatus, CandidateId, CleanerSession, Eligibility, TargetScan, CATALOG};
use common::Fixture;
use std::fs;
use std::io;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::Path;

fn row<'a>(rows: &'a [TargetScan], id: &str) -> &'a TargetScan {
    rows.iter().find(|row| row.target.id == id).unwrap()
}

fn allocated(path: &Path) -> io::Result<u64> {
    Ok(fs::symlink_metadata(path)?.blocks() * 512)
}

#[test]
fn assigns_nested_roots_and_links_once_and_preserves_outside_data() -> io::Result<()> {
    let parent = tempfile::tempdir()?;
    let fixture = Fixture::new_in(parent.path())?;
    let home = &fixture.context.user_home;
    let containers = home.join("Library/Containers");
    let docker = containers.join("com.docker.docker");
    let other = containers.join("other");
    let logs = home.join("Library/Logs");
    let crash = logs.join("DiagnosticReports");
    for path in [&other, &docker, &crash] {
        fs::create_dir_all(path)?;
    }
    let disk = docker.join("sparse");
    fs::write(&disk, b"allocated extent")?;
    fs::OpenOptions::new()
        .write(true)
        .open(&disk)?
        .set_len(1 << 30)?;
    fs::hard_link(&disk, other.join("another-name"))?;
    let report = crash.join("report");
    fs::write(&report, vec![7; 65536])?;
    let sentinel = parent.path().join("sentinel");
    fs::create_dir(&sentinel)?;
    fs::write(sentinel.join("contents"), b"outside")?;
    let link = containers.join("linked");
    symlink(&sentinel, &link)?;
    symlink(&sentinel, home.join("Library/Developer"))?;
    let mut session = CleanerSession::new(fixture.context.clone());
    let rows = session.scan();
    assert_eq!(rows.len(), 35);
    assert_eq!(rows.len(), CATALOG.len());
    assert_eq!(
        row(&rows, "docker-raw").estimated_bytes,
        Some(allocated(&docker)? + allocated(&disk)?)
    );
    let rest = row(&rows, "containers-other");
    assert_eq!(
        rest.estimated_bytes,
        Some(allocated(&containers)? + allocated(&other)? + allocated(&link)?)
    );
    assert_eq!(rest.child_count, 2);
    for id in &rest.children {
        let child = session.candidate(*id).unwrap();
        assert_eq!(child.parent, Some(rest.roots[0]));
        assert_eq!(child.catalog_id, rest.target.id);
        assert_eq!(child.display_path.parent(), Some(containers.as_path()));
        if child.display_path == link {
            assert_eq!(child.eligibility, Eligibility::Ineligible);
        }
    }
    assert_eq!(
        row(&rows, "user-logs").estimated_bytes,
        Some(allocated(&logs)?)
    );
    assert_eq!(
        row(&rows, "crashreporter").estimated_bytes,
        Some(allocated(&crash)? + allocated(&report)?)
    );
    assert_eq!(row(&rows, "xcode-derived").estimated_bytes, None);
    assert_eq!(row(&rows, "generic-cache").access, AccessStatus::Missing);
    assert_eq!(row(&rows, "generic-cache").estimated_bytes, Some(0));
    assert_eq!(row(&rows, "snapshots").estimated_bytes, None);
    assert!(row(&rows, "snapshots").roots.is_empty());
    assert_eq!(fs::read(sentinel.join("contents"))?, b"outside");
    assert!(fixture.sandbox.path().exists());
    let old_id = CandidateId::from_value(rest.roots[0].value());
    session.scan();
    assert!(session.candidate(old_id).is_none());
    Ok(())
}

#[test]
fn ranks_direct_children_across_roots_and_keeps_protected_entries() -> io::Result<()> {
    let parent = tempfile::tempdir()?;
    let fixture = Fixture::new_in(parent.path())?;
    let home = &fixture.context.user_home;
    let support = home.join("Library/Application Support");
    for editor in ["Cursor", "Code"] {
        let root = support.join(editor);
        fs::create_dir_all(&root)?;
        for i in 0..15 {
            fs::write(root.join(i.to_string()), vec![1; i * 4096])?;
        }
    }
    fs::create_dir_all(home.join("Library/Messages"))?;
    fs::create_dir_all(fixture.context.system_root.join("private/var/log"))?;
    fs::write(
        fixture.context.system_root.join("private/var/log/daily"),
        b"log",
    )?;
    let mut session = CleanerSession::new(fixture.context.clone());
    let rows = session.scan();
    let editors = row(&rows, "electron-caches");
    assert_eq!(editors.child_count, 30);
    assert_eq!(editors.children.len(), 20);
    let mut previous = u64::MAX;
    for id in &editors.children {
        let child = session.candidate(*id).unwrap();
        let root = session.candidate(child.parent.unwrap()).unwrap();
        assert_eq!(
            child.display_path.parent(),
            Some(root.display_path.as_path())
        );
        let size = child.estimated_bytes.unwrap();
        assert!(size <= previous);
        previous = size;
    }
    for id in ["messages", "system-var-log"] {
        let target = row(&rows, id);
        assert_eq!(target.access, AccessStatus::Readable);
        for id in target.roots.iter().chain(&target.children) {
            assert_eq!(
                session.candidate(*id).unwrap().eligibility,
                Eligibility::Ineligible
            );
        }
    }
    let trash = session.candidate(row(&rows, "trash").roots[0]).unwrap();
    assert_eq!(trash.display_path, fixture.context.trash);
    Ok(())
}

#[test]
fn denied_directory_has_unknown_size_and_parent_has_partial_total() -> io::Result<()> {
    let parent = tempfile::tempdir()?;
    let fixture = Fixture::new_in(parent.path())?;
    let root = fixture.context.user_home.join("Library/Caches");
    let denied = root.join("denied");
    fs::create_dir_all(&denied)?;
    fs::write(root.join("known"), vec![1; 8192])?;
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000))?;
    // Privileged runners can still enumerate mode-000 directories.
    let can_read = fs::read_dir(&denied).is_ok();
    let mut session = CleanerSession::new(fixture.context.clone());
    let rows = session.scan();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700))?;
    let caches = row(&rows, "user-caches");
    if !can_read {
        assert_eq!(caches.access, AccessStatus::Partial);
        assert_eq!(
            caches.estimated_bytes,
            Some(allocated(&root)? + allocated(&root.join("known"))?)
        );
        let child = caches
            .children
            .iter()
            .map(|id| session.candidate(*id).unwrap())
            .find(|c| c.display_path == denied)
            .unwrap();
        assert_eq!(child.estimated_bytes, None);
        assert_eq!(child.access, AccessStatus::NeedsAccess);
    }
    Ok(())
}
