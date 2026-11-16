//! The protected ("never default") list, on the pull/write path.
//!
//! A protected property is excluded from the default rule entirely: even when a
//! capture says a value is the engine default, it must stay in the file, both
//! for an exact-class entry (`Lighting.Brightness`) and for an `Instance` entry
//! reached through the superclass chain (`Model`/`Part` inherit `UniqueId`).
//!
//! `Archivable` is deliberately *not* protected: its default is `true`, so a
//! file that says `Archivable: true` is restating the engine and must lose the
//! key, while a chosen `false` stays.
//!
//! One test per process: the capture is read through a process-wide lookup.

use rovue_core::config::RovueConfig;
use rovue_core::defaults::DefaultRegistry;
use rovue_core::diff::{DiffEngine, StudioInstanceSnapshot};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;

fn install_capture() -> std::path::PathBuf {
    // `Brightness` is protected (`Lighting`) and one is an ordinary default
    // (`Part.Color`) that must still be dropped, so the test fails if the list
    // over-applies as well as if it under-applies.
    let mut registry = DefaultRegistry::with_origin(None, None);
    registry.insert("Part", "Color", json!("#A3A2A5"));
    registry.insert("Part", "Archivable", json!(true));
    registry.insert("Model", "Archivable", json!(true));
    registry.insert("Lighting", "Brightness", json!(2.0));
    let path = std::env::temp_dir().join(format!("rovue-protected-{}.json", std::process::id()));
    registry.save(&path).expect("capture written");
    path
}

#[test]
fn protected_defaults_are_never_omitted_on_a_pull() {
    let capture = install_capture();
    std::env::set_var("ROVUE_DEFAULTS", &capture);

    let project = tempfile::tempdir().expect("temp dir");
    std::env::set_current_dir(project.path()).expect("enter the project");
    let watch_dir = project.path().join("src");
    fs::create_dir_all(&watch_dir).expect("watch dir");
    let config = RovueConfig::default_project(Some("Protected"));

    let part_properties = BTreeMap::from([
        // Ordinary default: the file must lose it.
        ("Color".to_string(), json!("#A3A2A5")),
        // Built-in default: `true` must be omitted, not protected.
        ("Archivable".to_string(), json!(true)),
        // A value somebody chose: stays regardless.
        ("Size".to_string(), json!("4, 1, 2")),
    ]);
    let model_properties = BTreeMap::from([
        // Built-in default on another class: must be omitted too.
        ("Archivable".to_string(), json!(true)),
    ]);
    let kept_properties = BTreeMap::from([
        // A chosen `false` is not the engine default and must stay.
        ("Archivable".to_string(), json!(false)),
    ]);
    let lighting_properties = BTreeMap::from([
        // Exact-class protected entry, and one the panel can edit.
        ("Brightness".to_string(), json!(2.0)),
    ]);

    let snapshot = vec![
        StudioInstanceSnapshot {
            path: "Workspace/Keep".to_string(),
            class_name: "Part".to_string(),
            properties: Some(part_properties),
            attributes: None,
            tags: None,
            script_content: None,
        },
        StudioInstanceSnapshot {
            path: "Workspace/KeepModel".to_string(),
            class_name: "Model".to_string(),
            properties: Some(model_properties),
            attributes: None,
            tags: None,
            script_content: None,
        },
        StudioInstanceSnapshot {
            path: "Workspace/KeepFalse".to_string(),
            class_name: "Part".to_string(),
            properties: Some(kept_properties),
            attributes: None,
            tags: None,
            script_content: None,
        },
        StudioInstanceSnapshot {
            path: "Lighting".to_string(),
            class_name: "Lighting".to_string(),
            properties: Some(lighting_properties),
            attributes: None,
            tags: None,
            script_content: None,
        },
    ];

    DiffEngine::apply_studio_snapshot_to_disk(&snapshot, &watch_dir, &config, None)
        .expect("snapshot applied to disk");

    let part_meta = fs::read_to_string(watch_dir.join("Workspace").join("Keep").join("meta.yaml"))
        .expect("part meta.yaml");
    assert!(
        !part_meta.contains("Color"),
        "an ordinary default must still be dropped:\n{part_meta}"
    );
    assert!(
        !part_meta.contains("Archivable"),
        "`Archivable: true` is the engine default and must be omitted:\n{part_meta}"
    );
    assert!(
        part_meta.contains("Size"),
        "a chosen value must survive:\n{part_meta}"
    );

    let model_meta = fs::read_to_string(
        watch_dir
            .join("Workspace")
            .join("KeepModel")
            .join("meta.yaml"),
    )
    .expect("model meta.yaml");
    assert!(
        !model_meta.contains("Archivable"),
        "the built-in default applies to every Instance subclass:\n{model_meta}"
    );

    let kept_meta = fs::read_to_string(
        watch_dir
            .join("Workspace")
            .join("KeepFalse")
            .join("meta.yaml"),
    )
    .expect("kept meta.yaml");
    assert!(
        kept_meta.contains("Archivable: false"),
        "a chosen `false` is not the default and must stay:\n{kept_meta}"
    );

    let lighting_meta = fs::read_to_string(watch_dir.join("Lighting").join("meta.yaml"))
        .expect("lighting meta.yaml");
    assert!(
        lighting_meta.contains("Brightness"),
        "Lighting.Brightness is protected and must never be omitted:\n{lighting_meta}"
    );

    let _ = fs::remove_file(&capture);
}
