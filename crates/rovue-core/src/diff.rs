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
use tracing::warn;

fn deserialize_optional_map<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<BTreeMap<String, JsonValue>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct MapOrSeqVisitor;

    impl<'de> serde::de::Visitor<'de> for MapOrSeqVisitor {
        type Value = Option<BTreeMap<String, JsonValue>>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a map, empty sequence, or null")
        }

        fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_seq<A>(self, _seq: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            Ok(None)
        }

        fn visit_map<M>(self, mut access: M) -> std::result::Result<Self::Value, M::Error>
        where
            M: serde::de::MapAccess<'de>,
        {
            let mut map = BTreeMap::new();
            while let Some((key, value)) = access.next_entry()? {
                map.insert(key, value);
            }
            Ok(Some(map))
        }
    }

    deserializer.deserialize_any(MapOrSeqVisitor)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioInstanceSnapshot {
    pub path: String,
    #[serde(rename = "ClassName")]
    pub class_name: String,
    #[serde(
        rename = "Properties",
        default,
        deserialize_with = "deserialize_optional_map"
    )]
    pub properties: Option<BTreeMap<String, JsonValue>>,
    #[serde(
        rename = "Attributes",
        default,
        deserialize_with = "deserialize_optional_map"
    )]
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
                    .template("{prefix:.cyan.bold} [{bar:30.cyan/blue}] {pos}/{len} ({percent}%) {msg}")
                    .unwrap_or_else(|_| ProgressStyle::default_bar())
                    .progress_chars("━╾─"),
            );
            pb.set_prefix("[sync:disk]");
            Some(pb)
        } else {
            None
        };

        for item in studio_snapshot {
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

        if let Some(pb) = pb {
            pb.finish_and_clear();
        }

        Ok(())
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
        let config = RovueConfig::default_project("DiffTest");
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
