//! The audit's database-vs-capture comparison, with a synthetic capture.
//!
//! `rovue info --value-compatibility` has to answer "does the reflection
//! database agree with the engine the project captured?". These tests install a
//! capture by hand (the same `ROVUE_DEFAULTS` lookup the audit reads) and check
//! both halves: a deliberate divergence is named, an exact agreement is not, and
//! the two versions are reported so a caller can see what was compared.
//!
//! One test per process: the capture is read through a process-wide lookup.

use rovue_core::defaults::DefaultRegistry;
use rovue_core::reflection::ReflectionEngine;
use serde_json::json;

#[test]
fn the_audit_reports_versions_and_database_capture_conflicts() {
    let mut registry = DefaultRegistry::with_origin(
        Some("0.741.19.7411056".to_string()),
        Some("synthetic".to_string()),
    );
    // `Fire.Color` is described by the database as `#EC8B46`; a capture that
    // disagrees must surface as a conflict.
    registry.insert("Fire", "Color", json!("#000001"));
    // `Decal.Color3` is described as `#FFFFFF`; the same value must not be a
    // conflict (the comparison cannot be "anything unequal is a bug").
    registry.insert("Decal", "Color3", json!("#FFFFFF"));

    let path =
        std::env::temp_dir().join(format!("rovue-audit-capture-{}.json", std::process::id()));
    registry.save(&path).expect("capture written");
    std::env::set_var("ROVUE_DEFAULTS", &path);

    let audit = ReflectionEngine::audit_value_compatibility().expect("audit runs");

    assert_eq!(
        audit["captureStudioVersion"].as_str(),
        Some("0.741.19.7411056")
    );
    assert_eq!(audit["captureSource"].as_str(), Some("synthetic"));
    assert_eq!(audit["captureTrusted"].as_bool(), Some(true));

    let database_version = audit["databaseVersion"]
        .as_str()
        .expect("the audit names the database version");
    assert_eq!(
        database_version.split('.').count(),
        4,
        "the database version is generation.version.patch.commit: {database_version}"
    );
    assert!(
        database_version
            .split('.')
            .all(|part| part.parse::<u32>().is_ok()),
        "every version component is a number: {database_version}"
    );

    let conflicts = audit["defaultConflicts"]
        .as_array()
        .expect("defaultConflicts is an array");
    assert!(
        conflicts.len() <= 500,
        "the list is capped, got {}",
        conflicts.len()
    );
    let total = audit["defaultConflictsTotal"]
        .as_u64()
        .expect("defaultConflictsTotal is reported");
    assert!(total >= 1, "the deliberate Color divergence must be found");
    assert!(
        conflicts.iter().any(|conflict| {
            conflict["class"] == "Fire"
                && conflict["property"] == "Color"
                && conflict["dbValue"] == "#EC8B46"
                && conflict["capturedValue"] == "#000001"
        }),
        "Fire.Color must be reported as a conflict: {conflicts:?}"
    );
    assert!(
        !conflicts
            .iter()
            .any(|conflict| conflict["property"] == "Color3"),
        "an exact agreement must not be a conflict: {conflicts:?}"
    );

    let _ = std::fs::remove_file(&path);
}
