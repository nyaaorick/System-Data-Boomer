#![cfg(unix)]
mod common;

use cleaner_core::{CandidateKind, CleanerSession, CleanupMode, CleanupResult, Eligibility};
use common::Fixture;
use std::fs;
use std::io;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::Path;

fn write(home: &Path, path: &str) -> io::Result<()> {
    let file = home.join(path);
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(file, b"fixture contents")
}

#[test]
fn mixed_tool_homes_only_authorize_attributed_caches() -> io::Result<()> {
    for mode in [CleanupMode::Trash, CleanupMode::Permanent] {
        let fixture = Fixture::new_in(&std::env::temp_dir())?;
        let home = &fixture.context.user_home;
        let project = "Library/Developer/Xcode/DerivedData/App-abcdefghijklmnopqrstuvwxyzab";
        let build = format!("{project}/Build");
        let checkout = format!("{project}/SourcePackages/checkouts/App/main.swift");
        let caches = [
            ("xcode-derived", build.as_str()),
            ("npm-cache", ".npm/_cacache/content-v2"),
            ("gradle-cache", ".gradle/caches/modules-2/files-2.1"),
            ("generic-cache", ".cache/pip/http-v2"),
        ];
        let kept = [
            checkout.as_str(),
            "src/App/main.swift",
            ".gradle/gradle.properties",
            ".gradle/wrapper/dists/gradle/bin/gradle",
            ".gradle/caches/custom/local",
            "Library/Android/sdk/tools/tool",
            ".cache/tool/venv/bin/python",
            "Library/pnpm/pnpm",
            ".npm/_cacache/custom/notes",
            "Library/Developer/Xcode/DerivedData/unknown/Build/main.swift",
        ];
        for path in kept {
            write(home, path)?;
        }
        for (_, cache) in caches {
            write(home, &format!("{cache}/payload"))?;
        }
        let outside = fixture.sandbox.path().join("outside");
        write(&outside, "source")?;
        symlink(&outside, home.join(".npm/_cacache/index-v5"))?;
        let mut session = CleanerSession::new(fixture.context.clone());
        let rows = session.scan();
        let mut selected = Vec::new();
        for (catalog_id, cache) in caches {
            let path = home.join(cache);
            let matches: Vec<_> = session
                .candidates()
                .filter(|c| c.display_path == path)
                .collect();
            assert_eq!(matches.len(), 1);
            let item = matches[0];
            assert_eq!(item.catalog_id, catalog_id);
            assert_eq!(item.kind, CandidateKind::DeveloperArtifact);
            assert_eq!(item.eligibility, Eligibility::Eligible);
            assert!(!item.reason.is_empty());
            assert_eq!(
                item.estimated_bytes,
                Some(512 * (path.metadata()?.blocks() + path.join("payload").metadata()?.blocks()))
            );
            let row = rows.iter().find(|r| r.target.id == catalog_id).unwrap();
            assert!(row.children.contains(&item.id));
            let root = session.candidate(row.roots[0]).unwrap();
            let breakdown: u64 = row
                .children
                .iter()
                .map(|id| session.candidate(*id).unwrap().estimated_bytes.unwrap())
                .sum();
            assert_eq!(
                row.estimated_bytes,
                Some(root.display_path.metadata()?.blocks() * 512 + breakdown)
            );
            selected.push(item.id);
        }
        let blocked: Vec<_> = session
            .candidates()
            .filter(|c| {
                rows.iter()
                    .any(|r| r.target.id == c.catalog_id && r.target.group == "developer")
            })
            .filter(|c| !selected.contains(&c.id))
            .map(|c| {
                assert_eq!(c.eligibility, Eligibility::Ineligible);
                c.id
            })
            .collect();
        for id in blocked {
            assert!(session.preview(&[id], mode).is_err());
        }
        let preview = session.preview(&selected, mode).unwrap();
        let required = session.approval(preview).unwrap().required.clone();
        let outcomes = session.execute(preview, &required).unwrap();
        assert_eq!(outcomes.len(), caches.len());
        assert!(outcomes
            .iter()
            .all(|o| matches!(o.result, CleanupResult::Completed { .. })));
        for (_, cache) in caches {
            assert!(!home.join(cache).exists());
            if mode == CleanupMode::Trash {
                let name = Path::new(cache).file_name().unwrap();
                assert!(fixture.context.trash.join(name).join("payload").is_file());
            }
        }
        for path in kept {
            assert_eq!(fs::read(home.join(path))?, b"fixture contents", "{path}");
        }
        assert!(home.join(".npm/_cacache/index-v5").is_symlink());
        assert_eq!(fs::read(outside.join("source"))?, b"fixture contents");
    }
    Ok(())
}

#[test]
fn redirected_trash_cannot_empty_a_directory_inside_the_sdk() -> io::Result<()> {
    let mut fixture = Fixture::new_in(&std::env::temp_dir())?;
    let sdk = fixture.context.user_home.join("Library/Android/sdk");
    write(&sdk, "tools/bin/tool")?;
    fixture.context.trash = sdk.clone();
    let mut session = CleanerSession::new(fixture.context);
    let rows = session.scan();
    let trash = rows.iter().find(|r| r.target.id == "trash").unwrap();
    assert!(session
        .preview(&trash.roots, CleanupMode::Permanent)
        .is_err());
    assert_eq!(fs::read(sdk.join("tools/bin/tool"))?, b"fixture contents");
    Ok(())
}

#[test]
fn small_build_caches_remain_selectable_below_the_breakdown_limit() -> io::Result<()> {
    let fixture = Fixture::new_in(&std::env::temp_dir())?;
    let gradle = fixture.context.user_home.join(".gradle");
    fs::create_dir_all(&gradle)?;
    for index in 0..25 {
        fs::write(gradle.join(format!("local-{index}")), vec![1; 65536])?;
    }
    write(&gradle, "caches/build-cache-1/entry")?;
    let mut session = CleanerSession::new(fixture.context);
    let rows = session.scan();
    let row = rows.iter().find(|r| r.target.id == "gradle-cache").unwrap();
    let cache = row
        .children
        .iter()
        .map(|id| session.candidate(*id).unwrap())
        .find(|c| c.kind == CandidateKind::DeveloperArtifact)
        .unwrap();
    assert_eq!(cache.display_path, gradle.join("caches/build-cache-1"));
    assert_eq!(cache.eligibility, Eligibility::Eligible);
    assert!(session.preview(&[cache.id], CleanupMode::Trash).is_ok());
    Ok(())
}
