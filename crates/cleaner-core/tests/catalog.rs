//! Keep the native port in lockstep while the JavaScript catalog is in use.
use cleaner_core::{Risk, CATALOG};
use std::process::Command;

#[test]
fn preserves_all_authored_catalog_fields() {
    let result = Command::new("node")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args([
            "--input-type=module",
            "-e",
            r#"
            import {TARGETS} from './src/catalog.js';
            for (const t of TARGETS) {
                console.log([t.id, t.label, t.paths.join('\t'), t.group, t.tier,
                    t.what, t.why, t.ifDeleted, t.advice, t.regenerates, !!t.breakdown,
                    !!t.requiresRoot, !!t.headline, !!t.anomaly, t.virtual === 'snapshots',
                    t.reclaimCmd ?? '', (t.excludes ?? []).join('\t')].join('\0'));
            }
        "#,
        ])
        .output()
        .expect("run the JavaScript reference catalog");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let reference = String::from_utf8(result.stdout).unwrap();
    assert_eq!(reference.lines().count(), 35);
    assert_eq!(CATALOG.len(), 35);
    for (t, expected) in CATALOG.iter().zip(reference.lines()) {
        let tier = match t.tier {
            Risk::Safe => "SAFE",
            Risk::Caution => "CAUTION",
            Risk::Never => "NEVER",
        };
        let fields: &[&str] = &[
            t.id,
            t.label,
            &t.paths.join("\t"),
            t.group,
            tier,
            t.what,
            t.why,
            t.if_deleted,
            t.advice,
            &t.regenerates.to_string(),
            &t.breakdown.to_string(),
            &t.requires_root.to_string(),
            &t.headline.to_string(),
            &t.anomaly.to_string(),
            &t.snapshots.to_string(),
            t.reclaim_cmd.unwrap_or(""),
            &t.excludes.join("\t"),
        ];
        assert_eq!(fields.join("\0"), expected, "{}", t.id);
    }
}
