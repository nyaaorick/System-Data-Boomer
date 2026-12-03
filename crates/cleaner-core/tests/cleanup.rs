#![cfg(unix)]
mod common;

use cleaner_core::{CandidateId, CleanerSession, CleanupMode, CleanupResult, Confirmation};
use common::Fixture;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

fn fixture() -> Fixture {
    Fixture::new_in(&std::env::temp_dir()).unwrap()
}

fn write(path: &Path, contents: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn scan(fixture: &Fixture) -> CleanerSession {
    let mut session = CleanerSession::new(fixture.context.clone());
    session.scan();
    session
}

fn id(session: &CleanerSession, path: &Path) -> CandidateId {
    session
        .candidates()
        .find(|c| c.display_path == path)
        .unwrap()
        .id
}

fn cache(fixture: &Fixture) -> PathBuf {
    fixture.context.user_home.join("Library/Caches")
}

#[test]
fn trash_keeps_the_root_recovers_nested_files_and_preserves_collisions() {
    let fixture = fixture();
    let cache = cache(&fixture);
    write(&cache.join("app/deep/data"), b"new");
    write(&cache.join("loose"), b"file");
    let trash = &fixture.context.trash;
    write(&trash.join("app/deep/data"), b"original");
    let mut session = scan(&fixture);
    let root = id(&session, &cache);
    let preview = session.preview(&[root], CleanupMode::default()).unwrap();
    assert!(cache.join("loose").is_file());
    let results = session.execute(preview, &BTreeMap::new()).unwrap();
    assert_eq!(results[0].target, root);
    assert!(
        matches!(results[0].result, CleanupResult::Completed { processed_bytes } if processed_bytes > 0)
    );
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    assert_eq!(fs::read(trash.join("loose")).unwrap(), b"file");
    assert_eq!(fs::read(trash.join("app/deep/data")).unwrap(), b"original");
    let recovered = fs::read_dir(trash)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|path| path.is_dir() && path != &trash.join("app"))
        .unwrap();
    assert_eq!(fs::read(recovered.join("deep/data")).unwrap(), b"new");
    let log = fs::read_to_string(fixture.context.log_dir.join("actions.log")).unwrap();
    assert!(log.contains("TRASH") && log.contains("user-caches"));
    assert!(session.execute(preview, &BTreeMap::new()).is_err());
}

#[test]
fn permanent_cleanup_unlinks_nested_symlinks_and_removes_only_reviewed_children() {
    let fixture = fixture();
    let cache = cache(&fixture);
    let app = cache.join("app");
    write(&app.join("deep/data"), b"cache");
    write(&cache.join("other"), b"keep");
    let outside = fixture.sandbox.path().join("sentinel");
    write(&outside.join("precious"), b"outside");
    symlink(&outside, app.join("link")).unwrap();
    let mut session = scan(&fixture);
    let child = id(&session, &app);
    let preview = session.preview(&[child], CleanupMode::Permanent).unwrap();
    let result = session
        .execute(
            preview,
            &BTreeMap::from([(child, Confirmation::Acknowledge)]),
        )
        .unwrap();
    assert!(matches!(result[0].result, CleanupResult::Completed { .. }));
    assert!(!app.exists());
    assert_eq!(fs::read(cache.join("other")).unwrap(), b"keep");
    assert_eq!(fs::read(outside.join("precious")).unwrap(), b"outside");
    assert_eq!(fs::read_dir(&fixture.context.trash).unwrap().count(), 0);
    let log = fs::read_to_string(fixture.context.log_dir.join("actions.log")).unwrap();
    assert!(log.contains("DELETE") && log.contains("app"));
}

#[test]
fn permanent_cleanup_keeps_the_root_and_salvages_accessible_siblings() {
    let fixture = fixture();
    let cache = cache(&fixture);
    write(&cache.join("app/deep/data"), b"remove");
    let locked = cache.join("locked");
    write(&locked.join("inside"), b"locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0)).unwrap();
    let denied = fs::read_dir(&locked).is_err();
    let mut session = scan(&fixture);
    let root = id(&session, &cache);
    let preview = session.preview(&[root], CleanupMode::Permanent).unwrap();
    let outcomes = session
        .execute(
            preview,
            &BTreeMap::from([(root, Confirmation::Acknowledge)]),
        )
        .unwrap();
    if denied {
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            matches!(outcomes[0].result, CleanupResult::Partial { skipped, processed_bytes, .. } if skipped > 0 && processed_bytes > 0)
        );
        assert_eq!(fs::read(locked.join("inside")).unwrap(), b"locked");
    } else {
        assert!(matches!(
            outcomes[0].result,
            CleanupResult::Completed { .. }
        ));
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }
    assert!(cache.is_dir());
    assert!(!cache.join("app").exists());
}

#[test]
fn confirmations_bind_each_target_before_any_mutation() {
    let fixture = fixture();
    let safe = cache(&fixture).join("safe");
    let caution = fixture
        .context
        .user_home
        .join("Library/Group Containers/group.sample");
    write(&safe, b"cache");
    write(&caution, b"group data");
    let mut session = scan(&fixture);
    let safe_id = id(&session, &safe);
    let caution_id = id(&session, &caution);
    let ids = [safe_id, caution_id];
    let preview = session.preview(&ids, CleanupMode::Permanent).unwrap();
    let mut confirmations = BTreeMap::from([
        (safe_id, Confirmation::Acknowledge),
        (
            caution_id,
            Confirmation::TypedName("group containers".into()),
        ),
    ]);
    assert!(session.execute(preview, &confirmations).is_err());
    assert!(safe.exists() && caution.exists());
    confirmations.insert(
        caution_id,
        Confirmation::TypedName("Group Containers".into()),
    );
    assert!(session.execute(preview, &confirmations).is_err());
    let preview = session.preview(&ids, CleanupMode::Permanent).unwrap();
    assert!(session
        .execute(preview, &confirmations)
        .unwrap()
        .iter()
        .all(|o| matches!(o.result, CleanupResult::Completed { .. })));
    assert!(!safe.exists() && !caution.exists());
}

#[test]
fn caution_trash_requires_acknowledgment_and_rescans_expire_handles() {
    let fixture = fixture();
    let path = fixture
        .context
        .user_home
        .join("Library/Group Containers/group.sample");
    write(&path, b"group data");
    let mut session = scan(&fixture);
    let old = id(&session, &path);
    let preview = session.preview(&[old], CleanupMode::Trash).unwrap();
    assert!(session.execute(preview, &BTreeMap::new()).is_err());
    let preview = session.preview(&[old], CleanupMode::Trash).unwrap();
    let mut other = scan(&fixture);
    let other_id = id(&other, &path);
    let other_preview = other.preview(&[other_id], CleanupMode::Trash).unwrap();
    assert!(other
        .execute(
            preview,
            &BTreeMap::from([(other_id, Confirmation::Acknowledge)])
        )
        .is_err());
    session.scan();
    assert!(session.preview(&[old], CleanupMode::Trash).is_err());
    assert!(session
        .execute(preview, &BTreeMap::from([(old, Confirmation::Acknowledge)]))
        .is_err());
    assert!(path.is_file());
    let outcomes = other
        .execute(
            other_preview,
            &BTreeMap::from([(other_id, Confirmation::Acknowledge)]),
        )
        .unwrap();
    assert!(matches!(
        outcomes[0].result,
        CleanupResult::Completed { .. }
    ));
    assert_eq!(
        fs::read(fixture.context.trash.join("group.sample")).unwrap(),
        b"group data"
    );
}

#[test]
fn preview_rejects_broad_protected_overlapping_and_unknown_selections() {
    let fixture = fixture();
    let home = &fixture.context.user_home;
    let cache = cache(&fixture);
    let protected = home.join("Library/Messages");
    let containers = home.join("Library/Containers");
    let docker = containers.join("com.docker.docker");
    let system = fixture.context.system_root.join("private/var/log");
    for dir in [&cache, &protected, &docker, &system] {
        write(&dir.join("data"), b"keep");
    }
    symlink(&protected, cache.join("link")).unwrap();
    let mut session = scan(&fixture);
    let root = id(&session, &cache);
    let child = id(&session, &cache.join("data"));
    for invalid in [
        vec![],
        vec![root, root],
        vec![root, child],
        vec![child, root],
        vec![id(&session, &protected)],
        vec![id(&session, &system)],
        vec![id(&session, &containers)],
        vec![id(&session, &cache.join("link"))],
        vec![CandidateId::from_value(u64::MAX)],
    ] {
        assert!(
            session.preview(&invalid, CleanupMode::Trash).is_err(),
            "{invalid:?}"
        );
    }
    assert!(!session
        .candidates()
        .any(|c| c.catalog_id == "containers-other" && c.display_path == docker));
    assert_eq!(fs::read(docker.join("data")).unwrap(), b"keep");
}

#[test]
fn swapped_leaf_is_refused_while_an_independent_target_still_completes() {
    let fixture = fixture();
    let cache = cache(&fixture);
    let swapped = cache.join("app");
    let sibling = cache.join("other");
    let outside = fixture.sandbox.path().join("outside");
    write(&swapped.join("data"), b"original");
    write(&outside.join("data"), b"outside");
    write(&sibling, b"cache");
    let mut session = scan(&fixture);
    let first = id(&session, &swapped);
    let second = id(&session, &sibling);
    let preview = session
        .preview(&[first, second], CleanupMode::Trash)
        .unwrap();
    let saved = fixture.sandbox.path().join("saved");
    fs::rename(&swapped, &saved).unwrap();
    symlink(&outside, &swapped).unwrap();
    let outcomes = session.execute(preview, &BTreeMap::new()).unwrap();
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes
        .iter()
        .any(|o| o.target == first && matches!(o.result, CleanupResult::Refused { .. })));
    assert!(outcomes
        .iter()
        .any(|o| o.target == second && matches!(o.result, CleanupResult::Completed { .. })));
    assert!(swapped.is_symlink());
    assert_eq!(fs::read(outside.join("data")).unwrap(), b"outside");
    assert_eq!(fs::read(saved.join("data")).unwrap(), b"original");
    assert_eq!(
        fs::read(fixture.context.trash.join("other")).unwrap(),
        b"cache"
    );
}

#[test]
fn changed_ancestor_is_refused_even_when_the_selected_inode_is_unchanged() {
    for use_symlink in [false, true] {
        let fixture = fixture();
        let cache = cache(&fixture);
        let child = cache.join("selected");
        write(&child.join("data"), b"keep");
        let mut session = scan(&fixture);
        let child_id = id(&session, &child);
        let preview = session
            .preview(&[child_id], CleanupMode::Permanent)
            .unwrap();
        let saved = fixture.sandbox.path().join("saved");
        fs::rename(&cache, &saved).unwrap();
        if use_symlink {
            symlink(&saved, &cache).unwrap();
        } else {
            fs::create_dir(&cache).unwrap();
            fs::rename(saved.join("selected"), &child).unwrap();
        }
        let outcomes = session
            .execute(
                preview,
                &BTreeMap::from([(child_id, Confirmation::Acknowledge)]),
            )
            .unwrap();
        assert!(matches!(outcomes[0].result, CleanupResult::Refused { .. }));
        assert_eq!(fs::read(child.join("data")).unwrap(), b"keep");
    }
}

#[test]
fn a_replacement_between_scan_and_preview_needs_a_fresh_scan() {
    let fixture = fixture();
    let selected = cache(&fixture).join("selected");
    write(&selected, b"old");
    let mut session = scan(&fixture);
    let old = id(&session, &selected);
    fs::rename(&selected, fixture.sandbox.path().join("original")).unwrap();
    write(&selected, b"replacement");
    assert!(session.preview(&[old], CleanupMode::Trash).is_err());
    assert_eq!(fs::read(selected).unwrap(), b"replacement");
}

#[test]
fn trash_destination_swaps_and_trashing_the_trash_are_refused() {
    let fixture = fixture();
    let selected = cache(&fixture).join("selected");
    write(&selected, b"keep");
    let mut session = scan(&fixture);
    let trash = &fixture.context.trash;
    assert!(session
        .preview(&[id(&session, trash)], CleanupMode::Trash)
        .is_err());
    let preview = session
        .preview(&[id(&session, &selected)], CleanupMode::Trash)
        .unwrap();
    fs::rename(trash, fixture.sandbox.path().join("old-trash")).unwrap();
    fs::create_dir(trash).unwrap();
    assert!(session.execute(preview, &BTreeMap::new()).is_err());
    assert_eq!(fs::read(selected).unwrap(), b"keep");
    assert_eq!(fs::read_dir(trash).unwrap().count(), 0);
}

#[test]
fn trash_can_recover_a_directory_even_when_its_size_is_partial() {
    let fixture = fixture();
    let cache = cache(&fixture);
    let locked = cache.join("app/locked");
    write(&locked.join("data"), b"recover");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0)).unwrap();
    let mut session = scan(&fixture);
    let preview = session
        .preview(&[id(&session, &cache)], CleanupMode::Trash)
        .unwrap();
    let results = session.execute(preview, &BTreeMap::new()).unwrap();
    let moved = fixture.context.trash.join("app/locked");
    fs::set_permissions(&moved, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(results[0].result, CleanupResult::Completed { .. }));
    assert_eq!(fs::read(moved.join("data")).unwrap(), b"recover");
}

#[test]
fn redirected_trash_cannot_authorize_a_protected_catalog_path() {
    let mut fixture = fixture();
    let messages = fixture.context.user_home.join("Library/Messages");
    write(&messages.join("history"), b"protected");
    fixture.context.trash = messages.clone();
    let mut session = scan(&fixture);
    let trash = session
        .candidates()
        .find(|c| c.catalog_id == "trash")
        .unwrap()
        .id;
    assert!(session.preview(&[trash], CleanupMode::Permanent).is_err());
    assert_eq!(fs::read(messages.join("history")).unwrap(), b"protected");
}

#[test]
fn a_log_failure_is_reported_alongside_the_cleanup_result() {
    let fixture = fixture();
    let selected = cache(&fixture).join("selected");
    let sentinel = fixture.sandbox.path().join("sentinel");
    write(&selected, b"cache");
    write(&sentinel, b"outside");
    symlink(&sentinel, fixture.context.log_dir.join("actions.log")).unwrap();
    let mut session = scan(&fixture);
    let preview = session
        .preview(&[id(&session, &selected)], CleanupMode::Trash)
        .unwrap();
    let outcomes = session.execute(preview, &BTreeMap::new()).unwrap();
    assert!(matches!(
        outcomes[0].result,
        CleanupResult::Completed { .. }
    ));
    assert!(outcomes[0].log_error.is_some());
    assert_eq!(fs::read(sentinel).unwrap(), b"outside");
}

#[test]
fn permanent_cleanup_refuses_a_redirected_staging_directory() {
    let fixture = fixture();
    let selected = cache(&fixture).join("selected");
    write(&selected, b"reviewed");
    let outside = fixture.sandbox.path().join("outside");
    write(&outside.join("sentinel"), b"outside");
    symlink(&outside, fixture.context.log_dir.join("Pending cleanup")).unwrap();

    let mut session = scan(&fixture);
    let target = id(&session, &selected);
    let preview = session.preview(&[target], CleanupMode::Permanent).unwrap();
    let outcomes = session
        .execute(
            preview,
            &BTreeMap::from([(target, Confirmation::Acknowledge)]),
        )
        .unwrap();
    assert!(matches!(outcomes[0].result, CleanupResult::Failed { .. }));
    assert_eq!(fs::read(selected).unwrap(), b"reviewed");
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"outside");
    assert_eq!(fs::read_dir(outside).unwrap().count(), 1);
}
