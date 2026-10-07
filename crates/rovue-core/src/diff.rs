use crate::config::RovueConfig;
use crate::dom::RovueDom;
use crate::sync::SyncEngine;
use crate::yaml::MetaFile;
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioInstanceSnapshot {
    pub path: String,
    #[serde(rename = "ClassName")]
    pub class_name: String,
    #[serde(rename = "Properties", default)]
    pub properties: Option<BTreeMap<String, JsonValue>>,
    #[serde(rename = "Attributes", default)]
    pub attributes: Option<BTreeMap<String, JsonValue>>,
    #[serde(rename = "Tags", default)]
    pub tags: Option<Vec<String>>,
    #[serde(rename = "ScriptContent", default)]
    pub script_content: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffItemReport {
    pub path: String,
    pub class_name: String,
    pub diff_type: String, // "ADDED_IN_STUDIO", "ADDED_ON_DISK", "MODIFIED", "DELETED"
    pub details: String,
    pub studio_source: Option<String>,
    pub disk_source: Option<String>,
}

pub struct DiffEngine;

impl DiffEngine {
    pub fn compute_diff(
        disk_dom: &RovueDom,
        studio_snapshot: &[StudioInstanceSnapshot],
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> Vec<DiffItemReport> {
        let mut diffs = Vec::new();

        // Build normalized map of disk instances: roblox_path -> (node_path, RovueNode)
        let mut disk_by_roblox_path = HashMap::new();
        for (node_path, node) in &disk_dom.nodes {
            let rbx_path = SyncEngine::map_path_to_roblox(node_path, watch_dir, config);
            let norm_path = normalize_roblox_path(&rbx_path);
            if !is_ignored_roblox_path(&norm_path) {
                disk_by_roblox_path.insert(norm_path, (node_path, node));
            }
        }

        // Build normalized map of Studio instances: norm_path -> StudioInstanceSnapshot
        let mut studio_by_norm_path = HashMap::new();
        for item in studio_snapshot {
            let norm_path = normalize_roblox_path(&item.path);
            if !is_ignored_roblox_path(&norm_path) {
                studio_by_norm_path.insert(norm_path, item);
            }
        }

        let mut all_paths: HashSet<String> = HashSet::new();
        for k in disk_by_roblox_path.keys() {
            all_paths.insert(k.clone());
        }
        for k in studio_by_norm_path.keys() {
            all_paths.insert(k.clone());
        }

        let mut sorted_paths: Vec<String> = all_paths.into_iter().collect();
        sorted_paths.sort();

        for path in sorted_paths {
            let disk_item = disk_by_roblox_path.get(&path);
            let studio_item = studio_by_norm_path.get(&path);

            match (disk_item, studio_item) {
                (Some((_node_path, disk_node)), None) => {
                    // Exists on disk, not in Studio
                    diffs.push(DiffItemReport {
                        path: path.clone(),
                        class_name: disk_node.class_name.clone(),
                        diff_type: "ADDED_ON_DISK".to_string(),
                        details: format!(
                            "Exists on disk ({}) but missing in Roblox Studio",
                            disk_node.class_name
                        ),
                        studio_source: None,
                        disk_source: disk_node.script_content.clone(),
                    });
                }
                (None, Some(studio_inst)) => {
                    // Exists in Studio, not on disk
                    diffs.push(DiffItemReport {
                        path: path.clone(),
                        class_name: studio_inst.class_name.clone(),
                        diff_type: "ADDED_IN_STUDIO".to_string(),
                        details: format!(
                            "Exists in Roblox Studio ({}) but not yet saved to disk",
                            studio_inst.class_name
                        ),
                        studio_source: studio_inst.script_content.clone(),
                        disk_source: None,
                    });
                }
                (Some((_node_path, disk_node)), Some(studio_inst)) => {
                    // Exists in both: compare class, script content, or properties
                    let mut differences = Vec::new();

                    if disk_node.class_name != studio_inst.class_name {
                        differences.push(format!(
                            "Class mismatch: Disk is '{}', Studio is '{}'",
                            disk_node.class_name, studio_inst.class_name
                        ));
                    }

                    let disk_script = disk_node.script_content.as_deref().unwrap_or("").trim();
                    let studio_script = studio_inst.script_content.as_deref().unwrap_or("").trim();

                    if (disk_node.script_content.is_some() || studio_inst.script_content.is_some())
                        && disk_script != studio_script
                    {
                        differences.push("Script source differs".to_string());
                    }

                    if tags_differ(disk_node.tags.as_ref(), studio_inst.tags.as_ref()) {
                        differences.push("Tags differ".to_string());
                    }

                    if attributes_differ(
                        disk_node.attributes.as_ref(),
                        studio_inst.attributes.as_ref(),
                    ) {
                        differences.push("Attributes differ".to_string());
                    }

                    if !differences.is_empty() {
                        diffs.push(DiffItemReport {
                            path: path.clone(),
                            class_name: studio_inst.class_name.clone(),
                            diff_type: "MODIFIED".to_string(),
                            details: differences.join("; "),
                            studio_source: studio_inst.script_content.clone(),
                            disk_source: disk_node.script_content.clone(),
                        });
                    }
                }
                (None, None) => {}
            }
        }

        diffs
    }

    pub fn apply_studio_snapshot_to_disk(
        studio_snapshot: &[StudioInstanceSnapshot],
        watch_dir: &Path,
        config: &RovueConfig,
        sync_engine: Option<&SyncEngine>,
    ) -> Result<()> {
        use indicatif::{ProgressBar, ProgressStyle};

        let total = studio_snapshot.len() as u64;
        let pb = if total > 0 {
            let pb = ProgressBar::new(total);
            pb.set_style(
                ProgressStyle::default_bar()
                    .template(
                        "{prefix:.cyan.bold} [{bar:30.cyan/blue}] {pos}/{len} ({percent}%) {msg}",
                    )
                    .unwrap_or_else(|_| ProgressStyle::default_bar())
                    .progress_chars("━╾─"),
            );
            pb.set_prefix("[sync:disk]");
            Some(pb)
        } else {
            None
        };

        // A Studio snapshot describes the whole DataModel, but a project only
        // owns the subtrees its sync rules target. Writing anything else lands
        // next to the project files and the next push then tries to recreate
        // services inside the project tree.
        let mut outside_scope: Vec<String> = Vec::new();

        for item in studio_snapshot {
            if !path_is_in_sync_scope(&item.path, config) {
                outside_scope.push(item.path.clone());
                continue;
            }

            if let Some(ref pb) = pb {
                pb.set_message(item.path.clone());
            }

            let disk_dir = SyncEngine::map_roblox_to_disk(&item.path, watch_dir, config);
            let meta_path = disk_dir.join("meta.yaml");
            let script_path = disk_dir.join("init.luau");

            if let Some(engine) = sync_engine {
                engine.lock_path(&disk_dir);
                engine.lock_path(&meta_path);
                engine.lock_path(&script_path);
            }

            if let Err(e) = fs::create_dir_all(&disk_dir) {
                warn!("Failed to create directory {:?}: {}", disk_dir, e);
                continue;
            }

            // Convert json properties to serde_yaml properties
            let mut yaml_properties = BTreeMap::new();
            if let Some(ref props) = item.properties {
                let mut mapped_props = serde_json::Map::new();
                for (k, v) in props {
                    mapped_props.insert(k.clone(), v.clone());
                }
                SyncEngine::map_instance_properties_to_workspace(
                    &mut mapped_props,
                    &item.class_name,
                    watch_dir,
                    config,
                );
                for (k, v) in mapped_props {
                    let (normalized_key, normalized_value) =
                        crate::reflection::ReflectionEngine::normalize_script_property(
                            &item.class_name,
                            &k,
                            &v,
                        );
                    if let Ok(yaml_val) = serde_yaml::to_value(normalized_value) {
                        let canonical_key =
                            crate::reflection::ReflectionEngine::canonicalize_property_name(
                                &item.class_name,
                                &normalized_key,
                            );
                        yaml_properties.insert(canonical_key, yaml_val);
                    }
                }
            }

            let mut yaml_attributes = None;
            if let Some(ref attrs) = item.attributes {
                let mut attr_map = BTreeMap::new();
                for (k, v) in attrs {
                    if let Ok(yaml_val) = serde_yaml::to_value(v) {
                        attr_map.insert(k.clone(), yaml_val);
                    }
                }
                if !attr_map.is_empty() {
                    yaml_attributes = Some(attr_map);
                }
            }

            let meta = MetaFile {
                class_name: item.class_name.clone(),
                properties: yaml_properties,
                attributes: yaml_attributes,
                tags: item.tags.clone(),
            };

            if let Err(e) = meta.save_atomic(&meta_path) {
                warn!("Failed to save metadata to {:?}: {}", meta_path, e);
                continue;
            }

            if let Some(ref source) = item.script_content {
                if let Err(e) = fs::write(&script_path, source) {
                    warn!("Failed to save script to {:?}: {}", script_path, e);
                }
            }

            if let Some(engine) = sync_engine {
                engine.lock_path(&disk_dir);
                engine.lock_path(&meta_path);
                engine.lock_path(&script_path);
            }

            if let Some(ref pb) = pb {
                pb.inc(1);
            }
        }

        if !outside_scope.is_empty() {
            warn!(
                "Ignored {} Studio instance(s) outside the project's sync rules: {}",
                outside_scope.len(),
                outside_scope
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }

        remove_instances_missing_from_snapshot(studio_snapshot, watch_dir, config, sync_engine)?;

        if let Some(pb) = pb {
            pb.finish_and_clear();
        }

        Ok(())
    }
}

/// Pull is authoritative for instances that Studio reported. Directories that
/// live inside a sync rule but were absent from the snapshot no longer exist in
/// Studio, so they are removed from disk as well. The watch root and rule
/// containers are never deleted.
fn remove_instances_missing_from_snapshot(
    studio_snapshot: &[StudioInstanceSnapshot],
    watch_dir: &Path,
    config: &RovueConfig,
    sync_engine: Option<&SyncEngine>,
) -> Result<()> {
    if studio_snapshot.is_empty() {
        return Ok(());
    }

    let scoped_paths: HashSet<String> = studio_snapshot
        .iter()
        .map(|item| normalize_roblox_path(&item.path))
        .collect();

    let mut stale: Vec<std::path::PathBuf> = Vec::new();
    for entry in walkdir::WalkDir::new(watch_dir)
        .into_iter()
        .filter_map(|entry| entry.ok())
    {
        let path = entry.path();
        if !entry.file_type().is_dir() || path == watch_dir {
            continue;
        }
        if !path.join("meta.yaml").exists() {
            continue;
        }
        let roblox_path =
            normalize_roblox_path(&SyncEngine::map_path_to_roblox(path, watch_dir, config));
        if is_ignored_roblox_path(&roblox_path) {
            continue;
        }
        if !path_is_inside_sync_scope(&roblox_path, config) {
            continue;
        }
        if !scoped_paths.contains(&roblox_path) {
            stale.push(path.to_path_buf());
        }
    }

    // Remove descendants before ancestors so a parent removal never hides a
    // nested stale directory.
    stale.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for path in stale {
        if let Some(engine) = sync_engine {
            engine.lock_path(&path);
        }
        if let Err(error) = fs::remove_dir_all(&path) {
            warn!("Failed to remove stale disk instance {:?}: {}", path, error);
        } else {
            info!(
                "Removed disk instance {:?} that no longer exists in Studio",
                path
            );
        }
    }
    Ok(())
}

/// Write-side counterpart of [`path_is_inside_sync_scope`].
///
/// The rule container itself is a real instance (`game/Workspace/Rovue` maps to
/// the project root), so it counts as in scope here.
///
/// `map_roblox_to_disk` falls back to mirroring any Studio path under the watch
/// directory. That is how a pull of a scoped project once copied the entire
/// place (Terrain, Camera, every map part) into `src/`, which the next push then
/// tried to recreate as services inside the project tree. Only write what a rule
/// actually owns.
pub(crate) fn path_is_in_sync_scope(roblox_path: &str, config: &RovueConfig) -> bool {
    let rules = config.effective_sync_rules();
    if rules.is_empty() {
        // No rules at all: the project mirrors its whole watch directory.
        return true;
    }

    let roblox_path = normalize_roblox_path(roblox_path);
    let roblox_path = roblox_path.trim_matches('/');
    for rule in rules {
        let target = normalize_roblox_path(&rule.target);
        let target = target.trim_matches('/');
        if target.is_empty() || target == "game" || target == "DataModel" {
            return true;
        }
        if roblox_path == target || roblox_path.starts_with(&format!("{target}/")) {
            return true;
        }
    }
    false
}

fn path_is_inside_sync_scope(roblox_path: &str, config: &RovueConfig) -> bool {
    for rule in config.effective_sync_rules() {
        let target = normalize_roblox_path(&rule.target);
        let target = target.trim_matches('/');
        if target.is_empty() || target == "game" || target == "DataModel" {
            return true;
        }
        // Equal to the rule container is not itself an instance to delete.
        if roblox_path.starts_with(&format!("{target}/")) {
            return true;
        }
    }
    false
}

fn tags_differ(disk: Option<&Vec<String>>, studio: Option<&Vec<String>>) -> bool {
    let mut disk_tags = disk.cloned().unwrap_or_default();
    let mut studio_tags = studio.cloned().unwrap_or_default();
    disk_tags.sort();
    disk_tags.dedup();
    studio_tags.sort();
    studio_tags.dedup();
    disk_tags != studio_tags
}

/// Compare attributes that are representable as plain scalars on both sides.
/// Structured attribute values are produced differently by Studio and disk, so
/// comparing them would report false differences on every run.
fn attributes_differ(
    disk: Option<&BTreeMap<String, serde_yaml::Value>>,
    studio: Option<&BTreeMap<String, JsonValue>>,
) -> bool {
    let empty = BTreeMap::new();
    let disk = disk.unwrap_or(&empty);
    let studio_empty = BTreeMap::new();
    let studio = studio.unwrap_or(&studio_empty);
    let mut keys: Vec<&String> = disk.keys().chain(studio.keys()).collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        let disk_value = disk.get(key).and_then(yaml_scalar_string);
        let studio_value = studio.get(key).and_then(json_scalar_string);
        if disk_value != studio_value {
            return true;
        }
    }
    false
}

fn yaml_scalar_string(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::Bool(value) => Some(value.to_string()),
        serde_yaml::Value::Number(value) => Some(value.to_string()),
        serde_yaml::Value::String(value) => Some(value.trim().to_string()),
        _ => None,
    }
}

fn json_scalar_string(value: &JsonValue) -> Option<String> {
    match value {
        JsonValue::Bool(value) => Some(value.to_string()),
        JsonValue::Number(value) => Some(value.to_string()),
        JsonValue::String(value) => Some(value.trim().to_string()),
        _ => None,
    }
}

fn normalize_roblox_path(path_str: &str) -> String {
    let s = path_str.trim().replace(['\\', '.'], "/");
    let clean = s
        .trim_start_matches("game/")
        .trim_start_matches("DataModel/")
        .trim_matches('/')
        .to_string();
    clean
}

fn is_ignored_roblox_path(norm_path: &str) -> bool {
    const IGNORED_PREFIXES: &[&str] = &["Workspace/Camera"];

    for ignored in IGNORED_PREFIXES {
        if norm_path == *ignored || norm_path.starts_with(&format!("{}/", ignored)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::RovueNode;
    use std::path::PathBuf;

    #[test]
    fn test_diff_engine_detects_added_in_studio_and_modified() {
        let config = RovueConfig::default_project(Some("DiffTest"));
        let mut dom = RovueDom::new();
        dom.nodes.insert(
            PathBuf::from("src/Workspace/ExistingScript"),
            RovueNode {
                name: "ExistingScript".to_string(),
                path: PathBuf::from("src/Workspace/ExistingScript"),
                class_name: "Script".to_string(),
                properties: BTreeMap::new(),
                attributes: None,
                tags: None,
                script_content: Some("print('Hello from Disk')".to_string()),
                children: Vec::new(),
            },
        );

        let studio_snapshot = vec![
            StudioInstanceSnapshot {
                path: "Workspace/ExistingScript".to_string(),
                class_name: "Script".to_string(),
                properties: None,
                attributes: None,
                tags: None,
                script_content: Some("print('Hello from Studio')".to_string()),
            },
            StudioInstanceSnapshot {
                path: "ReplicatedStorage/StudioPart".to_string(),
                class_name: "Part".to_string(),
                properties: None,
                attributes: None,
                tags: None,
                script_content: None,
            },
        ];

        let diffs = DiffEngine::compute_diff(&dom, &studio_snapshot, Path::new("src"), &config);
        assert_eq!(diffs.len(), 2);

        let modified = diffs
            .iter()
            .find(|d| d.path == "Workspace/ExistingScript")
            .unwrap();
        assert_eq!(modified.diff_type, "MODIFIED");

        let added = diffs
            .iter()
            .find(|d| d.path == "ReplicatedStorage/StudioPart")
            .unwrap();
        assert_eq!(added.diff_type, "ADDED_IN_STUDIO");
    }

    #[test]
    fn test_snapshot_application_ignores_instances_outside_sync_rules() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        fs::create_dir_all(&watch_dir).unwrap();

        // The shape of a project scoped to one subtree of the place.
        let mut config = RovueConfig::default_project(None);
        config.sync = Some(vec![crate::config::SyncRule {
            name: None,
            src: PathBuf::from("src"),
            target: "game.Workspace.Rovue".to_string(),
        }]);

        let item = |path: &str, class_name: &str| StudioInstanceSnapshot {
            path: path.to_string(),
            class_name: class_name.to_string(),
            properties: None,
            attributes: None,
            tags: None,
            script_content: None,
        };

        let studio_snapshot = vec![
            item("game/Workspace/Terrain", "Terrain"),
            item("game/Players", "Players"),
            item("game/Lighting", "Lighting"),
            item("game/Workspace/Camera", "Camera"),
        ];

        DiffEngine::apply_studio_snapshot_to_disk(&studio_snapshot, &watch_dir, &config, None)
            .expect("the snapshot should apply");

        // Without the scope guard the permissive mapping drops these next to the
        // project files (`src/Workspace/Terrain`, `src/Players`, ...), which the
        // next push then tries to recreate as services inside the project tree.
        // `map_roblox_to_disk` resolves relative to the process directory, so ask
        // it exactly where an unguarded pull would have written.
        for path in ["game/Workspace/Terrain", "game/Players", "game/Lighting"] {
            let stray = SyncEngine::map_roblox_to_disk(path, &watch_dir, &config);
            assert!(
                !stray.exists(),
                "{path} is outside the sync rules but reached disk at {stray:?}"
            );
        }

        let written: Vec<std::path::PathBuf> = fs::read_dir(&watch_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .collect();
        assert!(
            written.is_empty(),
            "only paths inside a sync rule may reach disk, found {written:?}"
        );
    }

    #[test]
    fn test_sync_scope_matches_rule_subtrees() {
        let mut scoped = RovueConfig::default_project(None);
        scoped.sync = Some(vec![crate::config::SyncRule {
            name: None,
            src: PathBuf::from("src"),
            target: "game.Workspace.Rovue".to_string(),
        }]);
        assert!(path_is_in_sync_scope("game/Workspace/Rovue", &scoped));
        assert!(path_is_in_sync_scope("Workspace.Rovue.UI.Button", &scoped));
        assert!(!path_is_in_sync_scope("Workspace.Terrain", &scoped));
        assert!(!path_is_in_sync_scope("Players", &scoped));

        // The default project owns every service.
        let services = RovueConfig::default_project(None);
        assert!(path_is_in_sync_scope("game/Players", &services));
        assert!(path_is_in_sync_scope(
            "game/StarterPlayer/StarterPlayerScripts",
            &services
        ));

        // A project without rules mirrors the whole watch directory.
        let mut mirror = RovueConfig::default_project(None);
        mirror.sync = Some(Vec::new());
        assert!(path_is_in_sync_scope("game/Anything", &mirror));
    }

    #[test]
    fn test_studio_snapshot_deserialization() {
        let json_pascal = serde_json::json!({
            "path": "Workspace/Part1",
            "ClassName": "Part",
            "Properties": { "Anchored": true },
            "Attributes": {},
            "Tags": ["TagA"],
            "ScriptContent": "return true"
        });

        let parsed: StudioInstanceSnapshot = serde_json::from_value(json_pascal).unwrap();
        assert_eq!(parsed.path, "Workspace/Part1");
        assert_eq!(parsed.class_name, "Part");
        assert_eq!(parsed.tags, Some(vec!["TagA".to_string()]));
        assert_eq!(parsed.script_content, Some("return true".to_string()));
    }
}
