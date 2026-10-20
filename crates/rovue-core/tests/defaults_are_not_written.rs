//! A file describes what an instance *is*, not what the engine already does.
//!
//! Roblox publishes no property default — its API dump carries `Default` on
//! function parameters only (2 459 properties, zero `Default` fields) — so the
//! only authority for one is the engine, reached through a capture. These tests
//! run the real write path with a capture installed and check what lands in
//! `meta.yaml`: a value that a fresh instance already holds must not be written,
//! and a value whose default nobody reported must never be dropped.
//!
//! One test per process: the capture is read through a process-wide lookup, so
//! a second test could not install a different one.

use rovue_core::config::RovueConfig;
use rovue_core::defaults::DefaultRegistry;
use rovue_core::diff::{DiffEngine, StudioInstanceSnapshot};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;

/// The capture the plugin would have written, installed the way the CLI reads
/// it (`ROVUE_DEFAULTS`), because that is the same lookup the write path uses.
fn install_capture(entries: [(&str, &str, serde_json::Value); 2]) -> std::path::PathBuf {
    let mut registry = DefaultRegistry::with_origin(None, None);
    for (class, property, value) in entries {
        registry.insert(class, property, value);
    }
    let path = std::env::temp_dir().join(format!("rovue-capture-{}.json", std::process::id()));
    registry.save(&path).expect("capture written");
    path
}

#[test]
fn a_pull_writes_only_what_is_not_a_default() {
    let capture = install_capture([
        ("Part", "Color", json!("#A3A2A5")),
        ("Part", "Anchored", json!(false)),
    ]);
    std::env::set_var("ROVUE_DEFAULTS", &capture);

    let project = tempfile::tempdir().expect("temp dir");
    // A sync rule's `src` is relative to the project root, and the CLI always
    // runs from there, so the process has to stand in the project for the write
    // path to resolve its paths the way `rovue pull` does. This test binary
    // holds a single test, so the working directory is its own to borrow.
    std::env::set_current_dir(project.path()).expect("enter the project");

    let watch_dir = project.path().join("src");
    fs::create_dir_all(&watch_dir).expect("watch dir");
    let config = RovueConfig::default_project(Some("Filtered"));

    let mut properties = BTreeMap::new();
    // The engine's own values, straight out of the capture.
    properties.insert("Color".to_string(), json!("#A3A2A5"));
    properties.insert("Anchored".to_string(), json!(false));
    // A value somebody actually chose.
    properties.insert("Size".to_string(), json!("4, 1, 2"));
    // No capture ever reported this one, so it stays whatever it says.
    properties.insert("Transparency".to_string(), json!(0.5));

    let snapshot = vec![StudioInstanceSnapshot {
        path: "Workspace/MyPart".to_string(),
        class_name: "Part".to_string(),
        properties: Some(properties),
        attributes: None,
        tags: None,
        script_content: None,
    }];

    DiffEngine::apply_studio_snapshot_to_disk(&snapshot, &watch_dir, &config, None)
        .expect("snapshot applied to disk");

    let meta_path = watch_dir.join("Workspace").join("MyPart").join("meta.yaml");
    let meta = fs::read_to_string(&meta_path).expect("meta.yaml written");

    assert!(
        meta.contains("ClassName: Part"),
        "the file still describes the instance:\n{meta}"
    );
    assert!(
        meta.contains("Size"),
        "a value that is not the class default belongs in the file:\n{meta}"
    );
    assert!(
        !meta.contains("Color") && !meta.contains("Anchored"),
        "a value equal to the engine default must not be written:\n{meta}"
    );
    assert!(
        meta.contains("Transparency"),
        "an unreported default must never make a real value disappear:\n{meta}"
    );

    let _ = fs::remove_file(&capture);
}
