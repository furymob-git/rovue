use crate::config::RovueConfig;
use crate::protocol::{SyncAction, SyncPayload};
use crate::reflection::ReflectionEngine;
use crate::yaml::MetaFile;
use crate::Result;
use serde_json::{json, Map, Value};
use serde_yaml::Value as YamlValue;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ECHO_GUARD_DURATION: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
struct EchoGuard {
    expires_at: Instant,
    _transaction_id: Option<String>,
    expected_fingerprint: Option<u64>,
}

#[derive(Clone)]
pub struct SyncEngine {
    // These guards suppress filesystem events caused by a Studio-originated
    // write. They intentionally remain active for the full window so duplicate
    // Windows watcher events cannot escape on the second or third notification.
    echo_suppression: Arc<Mutex<HashMap<PathBuf, EchoGuard>>>,
}

impl Default for SyncEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SyncEngine {
    pub fn new() -> Self {
        Self {
            echo_suppression: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn lock_path(&self, path: &Path) {
        self.mark_written(path, None);
    }

    pub fn lock_path_with_transaction(&self, path: &Path, transaction_id: &str) {
        self.mark_written(path, Some(transaction_id));
    }

    pub fn mark_written(&self, path: &Path, transaction_id: Option<&str>) {
        if let Ok(mut map) = self.echo_suppression.lock() {
            map.insert(
                Self::echo_key(path),
                EchoGuard {
                    expires_at: Instant::now() + ECHO_GUARD_DURATION,
                    _transaction_id: transaction_id.map(str::to_string),
                    expected_fingerprint: Self::file_fingerprint(path),
                },
            );
        }
    }

    pub fn is_locked(&self, path: &Path) -> bool {
        if let Ok(mut map) = self.echo_suppression.lock() {
            let now = Instant::now();
            map.retain(|_, guard| guard.expires_at > now);
            let key = Self::echo_key(path);
            let Some(guard) = map.get(&key) else {
                return false;
            };
            if let Some(expected) = guard.expected_fingerprint {
                if Self::file_fingerprint(path) != Some(expected) {
                    map.remove(&key);
                    return false;
                }
            }
            true
        } else {
            false
        }
    }

    pub fn unlock_path(&self, path: &Path) {
        if let Ok(mut map) = self.echo_suppression.lock() {
            map.remove(&Self::echo_key(path));
        }
    }

    pub fn normalize_path_str(p: &Path) -> String {
        let s = p.display().to_string().replace('\\', "/");
        let s = s
            .strip_prefix("//?/")
            .or_else(|| s.strip_prefix("\\\\?\\"))
            .unwrap_or(&s);
        s.trim_matches('/').to_string()
    }

    fn echo_key(path: &Path) -> PathBuf {
        PathBuf::from(Self::normalize_path_str(path))
    }

    fn file_fingerprint(path: &Path) -> Option<u64> {
        let bytes = fs::read(path).ok()?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        Some(hasher.finish())
    }

    pub fn map_path_to_roblox(dir_path: &Path, watch_dir: &Path, config: &RovueConfig) -> String {
        let dir_norm = Self::normalize_path_str(dir_path);
        let watch_norm = Self::normalize_path_str(watch_dir);

        let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let current_norm = Self::normalize_path_str(&current_dir);

        let rel_clean_str = if dir_norm == watch_norm {
            "".to_string()
        } else if dir_norm.starts_with(&format!("{}/", watch_norm)) {
            dir_norm
                .strip_prefix(&format!("{}/", watch_norm))
                .unwrap_or("")
                .to_string()
        } else if dir_norm.starts_with(&format!("{}/", current_norm)) {
            let sub = dir_norm
                .strip_prefix(&format!("{}/", current_norm))
                .unwrap_or("");
            sub.strip_prefix("src/").unwrap_or(sub).to_string()
        } else {
            dir_norm.clone()
        };

        let rel_clean = rel_clean_str.trim_matches('/');

        let sync_rules = config.effective_sync_rules();
        for rule in sync_rules {
            let target = rule.target.trim().replace('.', "/");
            let rule_src = rule.src.display().to_string().replace('\\', "/");
            let rule_src_clean = rule_src.trim_matches('/');
            let rule_src_relative =
                if rule_src_clean == "." || rule_src_clean.is_empty() || rule_src_clean == "src" {
                    ""
                } else {
                    rule_src_clean
                        .strip_prefix("src/")
                        .unwrap_or(rule_src_clean)
                };

            if rule_src_relative.is_empty() {
                if rel_clean.is_empty() {
                    return target;
                } else {
                    return format!("{}/{}", target, rel_clean);
                }
            } else if rel_clean == rule_src_relative
                || rel_clean.starts_with(&format!("{}/", rule_src_relative))
            {
                let sub = rel_clean
                    .strip_prefix(rule_src_relative)
                    .unwrap_or(rel_clean)
                    .trim_matches('/');
                if sub.is_empty() {
                    return target;
                } else {
                    return format!("{}/{}", target, sub);
                }
            }
        }

        if rel_clean.is_empty() {
            "game".to_string()
        } else {
            format!("game/{}", rel_clean)
        }
    }

    pub fn sanitize_path_segment(segment: &str) -> String {
        let sanitized = segment.replace(['<', '>', ':', '"', '|', '?', '*'], "_");

        let trimmed = sanitized.trim_end_matches([' ', '.']);
        if trimmed.is_empty() {
            "Unnamed".to_string()
        } else {
            let upper = trimmed.to_ascii_uppercase();
            if matches!(
                upper.as_str(),
                "CON"
                    | "PRN"
                    | "AUX"
                    | "NUL"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
            ) {
                format!("{}_", trimmed)
            } else {
                trimmed.to_string()
            }
        }
    }

    pub fn sanitize_relative_path(path: &Path) -> PathBuf {
        let mut result = PathBuf::new();
        for component in path.components() {
            match component {
                std::path::Component::Normal(os_str) => {
                    let name = os_str.to_string_lossy();
                    result.push(Self::sanitize_path_segment(&name));
                }
                // Never allow a Roblox-provided path to escape the watch root
                // through `..`, a drive prefix, or a rooted component.
                std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_) => {
                    continue;
                }
                std::path::Component::CurDir => {}
            }
        }
        result
    }

    pub fn map_roblox_to_disk(
        roblox_path: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> PathBuf {
        let norm_full = roblox_path.replace('.', "/");
        let norm_clean = norm_full
            .trim_start_matches("game/")
            .trim_start_matches("DataModel/")
            .trim_matches('/')
            .to_string();

        let sync_rules = config.effective_sync_rules();
        for rule in sync_rules {
            let target_full = rule.target.replace('.', "/");
            let target_clean = if target_full == "game" || target_full == "DataModel" {
                String::new()
            } else {
                target_full
                    .trim_start_matches("game/")
                    .trim_start_matches("DataModel/")
                    .trim_matches('/')
                    .to_string()
            };

            if target_clean.is_empty() {
                let p = if rule.src == Path::new(".") || rule.src.as_os_str().is_empty() {
                    PathBuf::from(&norm_clean)
                } else {
                    rule.src.join(&norm_clean)
                };
                return Self::sanitize_relative_path(&p);
            } else if norm_clean == target_clean {
                return Self::sanitize_relative_path(&rule.src);
            } else if norm_clean.starts_with(&format!("{}/", target_clean)) {
                let sub = norm_clean
                    .strip_prefix(&format!("{}/", target_clean))
                    .unwrap_or("")
                    .trim_matches('/');
                let p = rule.src.join(sub);
                return Self::sanitize_relative_path(&p);
            }
        }

        let p = watch_dir.join(&norm_clean);
        Self::sanitize_relative_path(&p)
    }

    /// Convert an Instance reference stored relative to the workspace into the
    /// Roblox path used on the wire. Disk metadata stays editor-friendly while
    /// the Studio plugin receives a resolvable DataModel path.
    pub fn instance_reference_to_roblox(
        reference: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> String {
        let reference = reference.trim().replace('\\', "/");
        if reference.is_empty() {
            return String::new();
        }
        if reference.starts_with("game/") || reference.starts_with("DataModel/") {
            return reference;
        }

        let watch_rel = Self::workspace_relative_path(watch_dir);
        for rule in config.effective_sync_rules() {
            let source = Self::relative_path_string(&rule.src);
            let candidate_prefix = if source == "." || source.is_empty() {
                watch_rel.clone()
            } else if !watch_rel.is_empty() && !source.starts_with(&watch_rel) {
                format!(
                    "{}/{}",
                    watch_rel.trim_matches('/'),
                    source.trim_matches('/')
                )
            } else {
                source.trim_matches('/').to_string()
            };
            let candidate_prefix = candidate_prefix.trim_matches('/').to_string();

            if candidate_prefix.is_empty() {
                return Self::join_roblox_path(&rule.target, &reference);
            }
            if reference == candidate_prefix {
                return Self::join_roblox_path(&rule.target, "");
            }
            if let Some(suffix) = reference.strip_prefix(&format!("{candidate_prefix}/")) {
                return Self::join_roblox_path(&rule.target, suffix);
            }
        }

        reference
    }

    /// Convert a Roblox Instance reference received from Studio back into the
    /// workspace-relative representation used by meta.yaml.
    pub fn instance_reference_to_workspace(
        reference: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> String {
        let reference = reference.trim().replace(['\\', '.'], "/");
        if reference.is_empty() {
            return reference;
        }

        let normalized = reference
            .trim_start_matches("game/")
            .trim_start_matches("DataModel/")
            .trim_matches('/');
        let watch_rel = Self::workspace_relative_path(watch_dir);
        for rule in config.effective_sync_rules() {
            let target_full = Self::relative_path_string(Path::new(&rule.target.replace('.', "/")));
            let target = if target_full == "game" || target_full == "DataModel" {
                String::new()
            } else {
                target_full
                    .trim_start_matches("game/")
                    .trim_start_matches("DataModel/")
                    .trim_matches('/')
                    .to_string()
            };
            let source = Self::relative_path_string(&rule.src);
            let source = if source == "." || source.is_empty() {
                watch_rel.clone()
            } else if !watch_rel.is_empty() && !source.starts_with(&watch_rel) {
                format!(
                    "{}/{}",
                    watch_rel.trim_matches('/'),
                    source.trim_matches('/')
                )
            } else {
                source
            };
            let source = source.trim_matches('/');

            if target.is_empty() {
                return Self::join_workspace_path(source, normalized);
            }
            if normalized == target {
                return source.to_string();
            }
            if let Some(suffix) = normalized.strip_prefix(&format!("{target}/")) {
                return Self::join_workspace_path(source, suffix);
            }
        }

        reference
    }

    pub fn map_instance_properties_to_roblox(
        properties: &BTreeMap<String, YamlValue>,
        class_name: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> BTreeMap<String, YamlValue> {
        properties
            .iter()
            .filter(|(key, _)| !ReflectionEngine::is_shadowed_property(class_name, key.as_str()))
            .map(|(key, value)| {
                let value = if ReflectionEngine::get_property_type(class_name, key).as_deref()
                    == Some("Instance")
                {
                    match value {
                        YamlValue::String(reference) => YamlValue::String(
                            Self::instance_reference_to_roblox(reference, watch_dir, config),
                        ),
                        _ => value.clone(),
                    }
                } else {
                    value.clone()
                };
                (key.clone(), value)
            })
            .collect()
    }

    pub fn instance_property_types(
        properties: &BTreeMap<String, YamlValue>,
        class_name: &str,
    ) -> BTreeMap<String, String> {
        // The plugin needs declared types whenever Studio reports a nil/default
        // value (for example CustomPhysicalProperties) or a compatible Roblox
        // representation (Font can otherwise look like EnumItem). Advertise all
        // reflected property types rather than only Instance references.
        properties
            .keys()
            .filter_map(|key| {
                ReflectionEngine::get_property_type(class_name, key)
                    .map(|type_name| (key.clone(), type_name))
            })
            .collect()
    }

    pub fn map_instance_properties_to_workspace(
        properties: &mut Map<String, Value>,
        class_name: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) {
        for (key, value) in properties.iter_mut() {
            if ReflectionEngine::get_property_type(class_name, key).as_deref() == Some("Instance") {
                if let Some(reference) = value.as_str() {
                    *value = Value::String(Self::instance_reference_to_workspace(
                        reference, watch_dir, config,
                    ));
                }
            }
        }
    }

    fn workspace_relative_path(path: &Path) -> String {
        let workspace = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            workspace.join(path)
        };
        Self::relative_path_string(absolute.strip_prefix(&workspace).unwrap_or(&absolute))
    }

    fn relative_path_string(path: &Path) -> String {
        path.to_string_lossy()
            .replace('\\', "/")
            .trim_matches('/')
            .to_string()
    }

    fn join_roblox_path(target: &str, suffix: &str) -> String {
        let target = target
            .trim()
            .replace('.', "/")
            .trim_matches('/')
            .to_string();
        let suffix = suffix.trim_matches('/');
        if suffix.is_empty() {
            target
        } else if target.is_empty() {
            suffix.to_string()
        } else {
            format!("{target}/{suffix}")
        }
    }

    fn join_workspace_path(prefix: &str, suffix: &str) -> String {
        let prefix = prefix.trim_matches('/');
        let suffix = suffix.trim_matches('/');
        if prefix.is_empty() {
            suffix.to_string()
        } else if suffix.is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}/{suffix}")
        }
    }

    pub fn process_file_change_with_config(
        &self,
        path: &Path,
        base_dir: &Path,
        config: &RovueConfig,
    ) -> Result<Option<SyncPayload>> {
        if self.is_locked(path) {
            return Ok(None);
        }

        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let roblox_path = Self::map_path_to_roblox(parent, base_dir, config);

        if filename == "init.luau" {
            let content = fs::read_to_string(path)?;
            let payload = SyncPayload::new(
                SyncAction::UpdateScript,
                json!({
                    "path": roblox_path,
                    "content": content
                }),
            );
            return Ok(Some(payload));
        }

        if filename == "meta.yaml" {
            let meta = MetaFile::load_from_file(path)?;
            let payload = SyncPayload::new(
                SyncAction::CreateInstance,
                json!({
                    "path": roblox_path,
                    "ClassName": meta.class_name,
                    "Properties": Self::map_instance_properties_to_roblox(&meta.properties, &meta.class_name, base_dir, config),
                    "PropertyTypes": Self::instance_property_types(&meta.properties, &meta.class_name),
                    "Attributes": meta.attributes.unwrap_or_default(),
                    "Tags": meta.tags.unwrap_or_default()
                }),
            );
            return Ok(Some(payload));
        }

        Ok(None)
    }

    pub fn process_file_remove_with_config(
        &self,
        path: &Path,
        base_dir: &Path,
        config: &RovueConfig,
    ) -> Result<Option<SyncPayload>> {
        if self.is_locked(path) {
            return Ok(None);
        }

        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        // Removing the last pieces of an instance (its directory is gone) must
        // remove the Studio instance deterministically, no matter which child
        // file the platform reports first. Otherwise a deleted script folder
        // can survive in Studio as an empty script.
        if filename == "init.luau" || filename == "meta.yaml" {
            let parent = path.parent().unwrap_or_else(|| Path::new("."));
            if !parent.exists() {
                let roblox_path = Self::map_path_to_roblox(parent, base_dir, config);
                let payload = SyncPayload::new(
                    SyncAction::RemoveInstance,
                    json!({
                        "path": roblox_path
                    }),
                );
                return Ok(Some(payload));
            }
            if filename == "init.luau" {
                let roblox_path = Self::map_path_to_roblox(parent, base_dir, config);
                let payload = SyncPayload::new(
                    SyncAction::UpdateScript,
                    json!({
                        "path": roblox_path,
                        "content": ""
                    }),
                );
                return Ok(Some(payload));
            }
            // Deleting meta.yaml alone does not remove a directory instance.
            return Ok(None);
        }

        let roblox_path = Self::map_path_to_roblox(path, base_dir, config);
        let payload = SyncPayload::new(
            SyncAction::RemoveInstance,
            json!({
                "path": roblox_path
            }),
        );
        Ok(Some(payload))
    }

    pub fn process_file_change(&self, path: &Path) -> Result<Option<SyncPayload>> {
        let dummy_config = RovueConfig::default_project(None);
        let base_dir = path.ancestors().nth(2).unwrap_or(Path::new("."));
        self.process_file_change_with_config(path, base_dir, &dummy_config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SyncRule;

    #[test]
    fn sanitize_relative_path_rejects_parent_dir_escapes() {
        assert_eq!(
            SyncEngine::sanitize_relative_path(Path::new("../../etc/passwd")),
            PathBuf::from("etc/passwd")
        );
        assert_eq!(
            SyncEngine::sanitize_relative_path(Path::new("a/../../b")),
            PathBuf::from("a/b")
        );
    }

    #[test]
    fn removing_files_from_a_deleted_instance_directory_emits_remove_instance() {
        let temp = tempfile::tempdir().unwrap();
        let watch_dir = temp.path().join("src");
        let instance_dir = watch_dir.join("Thing");
        fs::create_dir_all(&instance_dir).unwrap();
        fs::write(instance_dir.join("init.luau"), "print(1)").unwrap();
        fs::remove_dir_all(&instance_dir).unwrap();

        let config = RovueConfig::default_project(Some("Removal"));
        let engine = SyncEngine::new();
        for file in ["init.luau", "meta.yaml"] {
            let payload = engine
                .process_file_remove_with_config(&instance_dir.join(file), &watch_dir, &config)
                .unwrap()
                .expect("a removed instance file should emit a payload");
            assert_eq!(payload.action, SyncAction::RemoveInstance);
        }
    }

    #[test]
    fn imported_root_rule_maps_paths_from_watch_directory() {
        let mut config = RovueConfig::default_project(Some("Imported"));
        config.sync = Some(vec![SyncRule {
            name: None,
            src: PathBuf::from("."),
            target: "game".to_string(),
        }]);

        assert_eq!(
            SyncEngine::map_path_to_roblox(
                Path::new("src/ReplicatedStorage/Shared"),
                Path::new("src"),
                &config
            ),
            "game/ReplicatedStorage/Shared"
        );
    }

    #[test]
    fn echo_guard_suppresses_duplicate_windows_watcher_events() {
        let engine = SyncEngine::new();
        engine.lock_path(Path::new("C:/Project/src/NicePart/meta.yaml"));

        let watcher_path = Path::new(r"\\?\C:\Project\src\NicePart\meta.yaml");
        assert!(engine.is_locked(watcher_path));
        assert!(engine.is_locked(watcher_path));

        engine.unlock_path(watcher_path);
        assert!(!engine.is_locked(watcher_path));
    }

    #[test]
    fn echo_guard_allows_a_real_file_change_during_the_guard_window() {
        let path = std::env::temp_dir().join(format!("rovue-echo-{}", uuid::Uuid::new_v4()));
        fs::write(&path, "before").unwrap();
        let engine = SyncEngine::new();
        engine.lock_path(&path);
        fs::write(&path, "real user edit").unwrap();
        assert!(!engine.is_locked(&path));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn instance_reference_round_trips_between_workspace_and_roblox_paths() {
        let mut config = RovueConfig::default_project(Some("InstanceRefs"));
        config.sync = Some(vec![SyncRule {
            name: None,
            src: PathBuf::from("src/Shared"),
            target: "game.ReplicatedStorage.Shared".to_string(),
        }]);

        let roblox_path = SyncEngine::instance_reference_to_roblox(
            "src/Shared/Assets/Sound",
            Path::new("src"),
            &config,
        );
        assert_eq!(roblox_path, "game/ReplicatedStorage/Shared/Assets/Sound");
        assert_eq!(
            SyncEngine::instance_reference_to_workspace(&roblox_path, Path::new("src"), &config),
            "src/Shared/Assets/Sound"
        );
    }

    #[test]
    fn default_root_instance_reference_round_trips() {
        let config = RovueConfig::default_project(Some("DefaultRefs"));
        assert_eq!(
            SyncEngine::instance_reference_to_roblox(
                "src/Workspace/Target",
                Path::new("src"),
                &config,
            ),
            "Workspace/Target"
        );
        assert_eq!(
            SyncEngine::instance_reference_to_workspace(
                "Workspace/Target",
                Path::new("src"),
                &config,
            ),
            "src/Workspace/Target"
        );
        assert_eq!(
            SyncEngine::instance_reference_to_workspace(
                "game/Workspace/Target",
                Path::new("src"),
                &config,
            ),
            "src/Workspace/Target"
        );
    }

    #[test]
    fn multiple_sync_rules_keep_paths_isolated() {
        let mut config = RovueConfig::default_project(Some("MultipleRules"));
        config.sync = Some(vec![
            SyncRule {
                name: None,
                src: PathBuf::from("src/First"),
                target: "game.Workspace.First".to_string(),
            },
            SyncRule {
                name: None,
                src: PathBuf::from("src/Second"),
                target: "game.ServerStorage.Second".to_string(),
            },
        ]);

        assert_eq!(
            SyncEngine::map_path_to_roblox(Path::new("src/First/Thing"), Path::new("src"), &config,),
            "game/Workspace/First/Thing"
        );
        assert_eq!(
            SyncEngine::map_path_to_roblox(
                Path::new("src/Second/Thing"),
                Path::new("src"),
                &config,
            ),
            "game/ServerStorage/Second/Thing"
        );
    }

    #[test]
    fn raw_studio_instance_reference_maps_back_to_workspace_path() {
        let config = RovueConfig::default_project(Some("RawRefs"));
        assert_eq!(
            SyncEngine::instance_reference_to_workspace(
                "Workspace.Nodeal.Target",
                Path::new("src"),
                &config,
            ),
            "src/Workspace/Nodeal/Target"
        );
    }

    #[test]
    fn imported_root_rule_maps_studio_paths_back_to_disk() {
        let mut config = RovueConfig::default_project(Some("Imported"));
        config.sync = Some(vec![SyncRule {
            name: None,
            src: PathBuf::from("."),
            target: "game".to_string(),
        }]);

        assert_eq!(
            SyncEngine::map_roblox_to_disk(
                "game.ReplicatedStorage.Shared",
                Path::new("src"),
                &config
            ),
            PathBuf::from("ReplicatedStorage/Shared")
        );

        let default_config = RovueConfig::default_project(Some("Default"));
        assert_eq!(
            SyncEngine::map_roblox_to_disk(
                "game/Workspace/Baseplate",
                Path::new("src"),
                &default_config
            ),
            PathBuf::from("src/Workspace/Baseplate")
        );
    }
}
