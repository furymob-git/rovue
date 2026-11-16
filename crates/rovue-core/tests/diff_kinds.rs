//! The diff must line the disk tree up with the Studio snapshot even when the
//! project maps a source folder onto a named target.
//!
//! A project that syncs `src` onto `game.Workspace.Rovue` puts the disk path
//! `src/UI/Panel` at `Workspace/Rovue/UI/Panel` in Studio. If the two sides
//! disagree on that mapping, every instance is reported as "only on disk" and
//! the reconciliation window loses the "modified" entries it exists to show.

use rovue_core::config::{RovueConfig, TreeRule};
use rovue_core::diff::{DiffEngine, StudioInstanceSnapshot};
use rovue_core::dom::{RovueDom, RovueNode};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn node(path: &str, class: &str, script: Option<&str>) -> RovueNode {
    RovueNode {
        name: Path::new(path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string(),
        class_name: class.to_string(),
        path: PathBuf::from(path),
        script_content: script.map(str::to_string),
        properties: BTreeMap::new(),
        attributes: None,
        tags: None,
        children: Vec::new(),
    }
}

fn studio(path: &str, class: &str, script: Option<&str>) -> StudioInstanceSnapshot {
    StudioInstanceSnapshot {
        path: path.to_string(),
        class_name: class.to_string(),
        properties: None,
        attributes: None,
        tags: None,
        script_content: script.map(str::to_string),
    }
}

fn rovue_config() -> RovueConfig {
    let mut config = RovueConfig::default_project(Some("Rovue"));
    config.tree = Some(vec![TreeRule {
        name: None,
        src: PathBuf::from("src"),
        target: "game.Workspace.Rovue".to_string(),
        mode: None,
        ownership: None,
        ignore: Default::default(),
    }]);
    config
}

#[test]
fn a_tree_target_keeps_the_modified_entries_in_the_diff() {
    let config = rovue_config();

    let mut dom = RovueDom::new();
    dom.nodes.insert(
        PathBuf::from("src/UI/Panel"),
        node("src/UI/Panel", "ModuleScript", Some("print('disk')")),
    );
    dom.nodes.insert(
        PathBuf::from("src/UI/Theme"),
        node("src/UI/Theme", "ModuleScript", Some("print('theme')")),
    );

    let studio = vec![
        studio(
            "Workspace/Rovue/UI/Panel",
            "ModuleScript",
            Some("print('studio')"),
        ),
        studio("Workspace/Rovue/Extra", "Folder", None),
    ];

    let diffs = DiffEngine::compute_diff(&dom, &studio, Path::new("src"), &config);

    let panel = diffs
        .iter()
        .find(|item| item.path == "Workspace/Rovue/UI/Panel")
        .unwrap_or_else(|| panic!("the shared instance must be in the diff: {diffs:#?}"));
    assert_eq!(
        panel.diff_type, "MODIFIED",
        "an instance that exists on both sides must be reported as modified"
    );

    let theme = diffs
        .iter()
        .find(|item| item.path == "Workspace/Rovue/UI/Theme")
        .unwrap_or_else(|| panic!("the disk-only instance must be in the diff: {diffs:#?}"));
    assert_eq!(theme.diff_type, "ADDED_ON_DISK");

    let extra = diffs
        .iter()
        .find(|item| item.path == "Workspace/Rovue/Extra")
        .unwrap_or_else(|| panic!("the studio-only instance must be in the diff: {diffs:#?}"));
    assert_eq!(extra.diff_type, "ADDED_IN_STUDIO");
}

#[test]
fn a_merged_workspace_diffs_each_project_against_its_own_target() {
    // Two projects below one root, the shape `serve` merges. Mapping the second
    // project's tree onto the first project's target (or falling back to a raw
    // disk path) turns every one of its instances into a phantom difference.
    let project = tempfile::tempdir().expect("temp dir");
    let root = project.path();

    let mut config = RovueConfig::default_project(Some("NodealFramework"));
    config.root = PathBuf::from(".");
    config.mode = rovue_core::config::SyncMode::Bidirectional;
    config.priority = rovue_core::config::PriorityOption::Ask;
    config.tree = Some(vec![
        TreeRule {
            name: None,
            src: PathBuf::from("packages/plugin/src"),
            target: "game.Workspace.Nodeal".to_string(),
            mode: None,
            ownership: None,
            ignore: Default::default(),
        },
        TreeRule {
            name: None,
            src: PathBuf::from("packages/runtime/src"),
            target: "game.ReplicatedStorage.Global".to_string(),
            mode: None,
            ownership: None,
            ignore: Default::default(),
        },
    ]);

    let disk = |relative: &str, class: &str, script: Option<&str>| {
        node(&root.join(relative).to_string_lossy(), class, script)
    };

    let mut dom = RovueDom::new();
    dom.nodes.insert(
        root.join("packages/plugin/src"),
        disk("packages/plugin/src", "Folder", None),
    );
    dom.nodes.insert(
        root.join("packages/plugin/src/Handlers"),
        disk("packages/plugin/src/Handlers", "Folder", None),
    );
    dom.nodes.insert(
        root.join("packages/runtime/src"),
        disk("packages/runtime/src", "ModuleScript", Some("return {}")),
    );
    dom.nodes.insert(
        root.join("packages/runtime/src/Util"),
        disk(
            "packages/runtime/src/Util",
            "ModuleScript",
            Some("return 1"),
        ),
    );

    // The Studio side of exactly that tree: nothing more, nothing less.
    let studio = vec![
        studio("Workspace/Nodeal", "Folder", None),
        studio("Workspace/Nodeal/Handlers", "Folder", None),
        studio(
            "ReplicatedStorage/Global",
            "ModuleScript",
            Some("return {}"),
        ),
        studio(
            "ReplicatedStorage/Global/Util",
            "ModuleScript",
            Some("return 1"),
        ),
    ];

    // Both are in sync, and stay in sync when the diff runs again: a diff that
    // reports something the first time and nothing the second would make the
    // modal flicker on every reconnect.
    for pass in 0..2 {
        let diffs = DiffEngine::compute_diff(&dom, &studio, root, &config);
        assert!(
            diffs.is_empty(),
            "pass {pass} reported differences for identical trees: {diffs:#?}"
        );
    }

    // A disk-only instance belongs to its own project's target, and only that
    // entry is reported.
    dom.nodes.insert(
        root.join("packages/plugin/src/Extra"),
        disk("packages/plugin/src/Extra", "Folder", None),
    );
    let diffs = DiffEngine::compute_diff(&dom, &studio, root, &config);
    let paths: Vec<&str> = diffs.iter().map(|item| item.path.as_str()).collect();
    assert_eq!(paths, vec!["Workspace/Nodeal/Extra"], "got: {diffs:#?}");
    assert_eq!(diffs[0].diff_type, "ADDED_ON_DISK");
}

/// Known gap, recorded so it cannot be forgotten: the diff compares the class,
/// the script source, the tags and the attributes, but NOT the properties.
///
/// The two sides do not hold the same representation. The disk holds the
/// project's textual form (`Size: 10, 1, 10`) and Studio holds the serialized
/// form the plugin sends (`10,1,10`), so a textual comparison would report
/// differences that are only spelling. A false positive in the reconciliation
/// list is worse than a missing entry: it can make the user pick the wrong side.
///
/// The consequence today: an instance that exists on both sides and differs
/// only by a property is not listed at all. The transfer itself is still
/// correct — the property is written — the reconciliation just does not
/// enumerate it.
///
/// Flip this test to `#[test]` when the diff compares typed values on both
/// sides (the disk side would go through `ReflectionEngine::property_to_variant`,
/// the Studio side would need the same typing applied to the snapshot).
#[test]
#[ignore = "known gap: the diff does not compare instance properties"]
fn a_property_only_difference_is_reported_as_modified() {
    let config = rovue_config();

    let mut disk_part = node("src/Part", "Part", None);
    disk_part
        .properties
        .insert("Anchored".to_string(), serde_yaml::Value::Bool(true));

    let mut dom = RovueDom::new();
    dom.nodes.insert(PathBuf::from("src/Part"), disk_part);

    let mut studio_part = studio("Workspace/Rovue/Part", "Part", None);
    let mut properties = BTreeMap::new();
    properties.insert("Anchored".to_string(), serde_json::json!(false));
    studio_part.properties = Some(properties);

    let diffs = DiffEngine::compute_diff(&dom, &[studio_part], Path::new("src"), &config);

    let part = diffs
        .iter()
        .find(|item| item.path == "Workspace/Rovue/Part")
        .unwrap_or_else(|| panic!("the shared instance must be in the diff: {diffs:#?}"));
    assert_eq!(
        part.diff_type, "MODIFIED",
        "an instance that differs only by a property must still be reported as modified"
    );
}
