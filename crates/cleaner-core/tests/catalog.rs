//! Check every field against the catalog captured before the browser app was retired.
use cleaner_core::{Risk, CATALOG};

#[test]
fn preserves_all_authored_catalog_fields() {
    let reference = include_str!("data/catalog.tsv");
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
            &t.paths.join("|"),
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
            t.reclaim_cmd.unwrap_or(""),
            &t.excludes.join("|"),
            &t.snapshots.to_string(),
        ];
        assert_eq!(fields.join("\t"), expected, "{}", t.id);
    }
}
