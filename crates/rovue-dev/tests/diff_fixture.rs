//! The fixture place is a hand-written rbxlx exercising the three things the
//! diff must get right: a divergence (value matches the capture), a
//! non-divergence (value differs), and an uncomparable value (`WeldConstraint`
//! stores a `Ref`).

use rovue_dev::diff::{self, DiffOptions};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rovue-dev-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn detects_divergences_and_counts_uncomparable_values() {
    let work = temp_dir("diff-divergence");
    let options = DiffOptions {
        saved: fixture("saved-place.rbxlx"),
        capture: Some(fixture("capture.json")),
        capture_search_start: work.clone(),
        out_dir: work.clone(),
    };

    let report = diff::run(&options).expect("diff should run");
    assert!(!report.capture_missing);
    assert_eq!(report.studio_version.as_deref(), Some("test-studio"));

    let has = |class: &str, property: &str| {
        report
            .divergences
            .iter()
            .any(|entry| entry.class == class && entry.property == property)
    };

    // Studio wrote `Anchored = false`, and the capture agrees: a divergence.
    assert!(has("Part", "Anchored"), "Anchored should diverge");
    // `Material` is an enum: Studio writes `256`, the capture holds the item
    // name, and the two must be recognised as the same value.
    assert!(has("Part", "Material"), "enum value should diverge");
    assert!(has("Folder", "Archivable"), "Archivable should diverge");

    // The capture says `0.0` but Studio wrote `0.5`: not a default, so the
    // property is not a divergence.
    assert!(
        !has("Part", "Transparency"),
        "Transparency must not diverge"
    );

    let archivable = report
        .divergences
        .iter()
        .find(|entry| entry.class == "Folder" && entry.property == "Archivable")
        .expect("Archivable divergence");
    assert!(
        !archivable.already_protected,
        "Archivable is a built-in default, not a protected row"
    );

    // `WeldConstraint.Part0` is a `Ref`: structural, so counted, never compared.
    assert_eq!(
        report.uncomparable_values.len(),
        1,
        "{:?}",
        report.uncomparable_values
    );
    assert_eq!(report.uncomparable_values[0].class, "WeldConstraint");
    assert_eq!(report.uncomparable_values[0].kind, "Ref");

    // Both reports are written and the JSON round-trips.
    assert!(work.join("diff-report.md").is_file());
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(work.join("diff-report.json")).unwrap())
            .expect("report json");
    assert!(json["divergences"].as_array().unwrap().len() >= 3);

    let _ = std::fs::remove_dir_all(&work);
}

#[test]
fn a_missing_capture_reports_cleanly_instead_of_failing() {
    let work = temp_dir("diff-missing-capture");
    // Point the machine store at this empty directory: the real cache of
    // whoever runs the tests must not turn "missing" into "found".
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", &work);
    let options = DiffOptions {
        saved: fixture("saved-place.rbxlx"),
        capture: None,
        // An empty directory: the upward search finds no defaults.json here.
        capture_search_start: work.clone(),
        out_dir: work.clone(),
    };

    let report = diff::run(&options).expect("diff should run without a capture");
    assert!(report.capture_missing);
    assert!(report.capture.is_none());
    assert!(report.divergences.is_empty());
    assert!(report.db_capture_conflicts.is_empty());
    // The place still decoded, so the structural statistics are still useful.
    assert_eq!(report.classes_instantiated, 3);
    assert!(report.classes_not_instantiated.len() > 100);

    let _ = std::fs::remove_dir_all(&work);
}
