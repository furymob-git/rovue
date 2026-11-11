//! What a pull writes, and what it refuses to write.
//!
//! A Studio snapshot describes everything an instance holds, computed members
//! included. Writing them back restates the engine and contradicts the
//! canonical property beside them, so the pull drops them. It also refuses a
//! snapshot that two distinct instances would collapse onto one disk folder:
//! silently keeping the last one loses a whole instance.

use rovue_core::config::RovueConfig;
use rovue_core::diff::{DiffEngine, StudioInstanceSnapshot};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;

fn snapshot(path: &str, properties: BTreeMap<String, serde_json::Value>) -> StudioInstanceSnapshot {
    StudioInstanceSnapshot {
        path: path.to_string(),
        class_name: "Part".to_string(),
        properties: Some(properties),
        attributes: None,
        tags: None,
        script_content: None,
    }
}

#[test]
fn a_pull_writes_owned_values_and_refuses_colliding_names() {
    // Integration tests build the library without `cfg(test)`, so pin the
    // capture lookup away from this machine's real store.
    std::env::set_var(
        "ROVUE_DEFAULTS",
        std::env::temp_dir().join("rovue-pull-filter-no-capture.json"),
    );

    let project = tempfile::tempdir().expect("temp dir");
    std::env::set_current_dir(project.path()).expect("enter the project");
    let watch_dir = project.path().join("src");
    fs::create_dir_all(&watch_dir).expect("watch dir");
    let config = RovueConfig::default_project(Some("PullFilter"));

    let properties = BTreeMap::from([
        // Derived from the assembly: read-only.
        ("Mass".to_string(), json!(1.0)),
        // Hidden aliases of CFrame.
        ("Position".to_string(), json!("0, 5, 0")),
        ("Rotation".to_string(), json!("0, 0, 0")),
        // The value the project owns.
        (
            "CFrame".to_string(),
            json!("0, 5, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1"),
        ),
        ("Size".to_string(), json!("4, 1, 2")),
    ]);
    let mut part = snapshot("Workspace/Keep", properties);
    part.attributes = Some(BTreeMap::from([
        // Studio bookkeeping: not part of the project.
        ("RBX_OriginalTechnologyOnFileLoad".to_string(), json!(3)),
        ("Score".to_string(), json!(10)),
    ]));

    DiffEngine::apply_studio_snapshot_to_disk(&[part], &watch_dir, &config, None)
        .expect("snapshot applied");

    let meta = fs::read_to_string(watch_dir.join("Workspace").join("Keep").join("meta.yaml"))
        .expect("part meta.yaml");
    assert!(
        meta.contains("CFrame"),
        "owned value must be written:\n{meta}"
    );
    assert!(
        meta.contains("Size"),
        "owned value must be written:\n{meta}"
    );
    assert!(
        !meta.contains("Mass"),
        "read-only value must be dropped:\n{meta}"
    );
    assert!(
        !meta.contains("Position") && !meta.contains("Rotation"),
        "hidden CFrame aliases must be dropped:\n{meta}"
    );
    assert!(
        meta.contains("Score"),
        "user attribute must be written:\n{meta}"
    );
    assert!(
        !meta.contains("RBX_"),
        "Studio bookkeeping attributes must be dropped:\n{meta}"
    );

    // Two instances with one name cannot share a folder. The snapshot is
    // refused before anything is written, rather than keeping the last one.
    let duplicate_dir = watch_dir.join("Workspace").join("Dup");
    let twins = vec![
        snapshot("Workspace/Dup", BTreeMap::new()),
        snapshot("Workspace/Dup", BTreeMap::new()),
    ];
    DiffEngine::apply_studio_snapshot_to_disk(&twins, &watch_dir, &config, None)
        .expect("the same path reported twice is still one instance");
    assert!(duplicate_dir.join("meta.yaml").exists());

    // Windows drops a trailing space from a file name, so `Clash` and
    // `Clash ` (two distinct Studio instances) claim one folder.
    let collision = vec![
        snapshot("Workspace/Clash", BTreeMap::new()),
        snapshot("Workspace/Clash ", BTreeMap::new()),
    ];
    let error = DiffEngine::apply_studio_snapshot_to_disk(&collision, &watch_dir, &config, None)
        .expect_err("two names that sanitize to one folder must be refused");
    let message = error.to_string();
    assert!(
        message.contains("Clash"),
        "the error must name the colliding instance: {message}"
    );
    assert!(
        !watch_dir.join("Workspace").join("Clash").exists(),
        "a refused snapshot must not write anything"
    );
}
