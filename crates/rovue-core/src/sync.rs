use crate::config::RovueConfig;
use crate::protocol::{SyncAction, SyncPayload};
use crate::yaml::MetaFile;
use crate::Result;
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct SyncEngine {
    echo_suppression: Arc<Mutex<HashMap<PathBuf, Instant>>>,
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
        if let Ok(mut map) = self.echo_suppression.lock() {
            map.insert(path.to_path_buf(), Instant::now() + Duration::from_secs(2));
        }
    }

    pub fn is_locked(&self, path: &Path) -> bool {
        if let Ok(mut map) = self.echo_suppression.lock() {
            let now = Instant::now();
            map.retain(|_, expiry| *expiry > now);
            map.contains_key(path)
        } else {
            false
        }
    }

    pub fn unlock_path(&self, path: &Path) {
        if let Ok(mut map) = self.echo_suppression.lock() {
            map.remove(path);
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

            if rule_src_clean == "." || rule_src_clean.is_empty() || rule_src_clean == "src" {
                if rel_clean.is_empty() {
                    return target;
                } else {
                    return format!("{}/{}", target, rel_clean);
                }
            } else if rel_clean == rule_src_clean
                || rel_clean.starts_with(&format!("{}/", rule_src_clean))
            {
                let sub = rel_clean
                    .strip_prefix(rule_src_clean)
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
            "game/ReplicatedStorage".to_string()
        } else {
            format!("game/ReplicatedStorage/{}", rel_clean)
        }
    }

    pub fn map_roblox_to_disk(
        roblox_path: &str,
        watch_dir: &Path,
        config: &RovueConfig,
    ) -> PathBuf {
        let watch_abs = fs::canonicalize(watch_dir).unwrap_or_else(|_| watch_dir.to_path_buf());

        let norm_full = roblox_path.replace('.', "/");
        let norm_clean = norm_full
            .trim_start_matches("game/")
            .trim_start_matches("DataModel/")
            .trim_matches('/')
            .to_string();

        let sync_rules = config.effective_sync_rules();
        for rule in sync_rules {
            let target_full = rule.target.replace('.', "/");
            let target_clean = target_full
                .trim_start_matches("game/")
                .trim_start_matches("DataModel/")
                .trim_matches('/')
                .to_string();

            if norm_clean == target_clean {
                return watch_abs.clone();
            } else if norm_clean.starts_with(&format!("{}/", target_clean)) {
                let sub = norm_clean
                    .strip_prefix(&format!("{}/", target_clean))
                    .unwrap_or("");
                return watch_abs.join(sub);
            }
        }

        let fallback_sub = norm_clean
            .trim_start_matches("Workspace/")
            .trim_start_matches("ReplicatedStorage/")
            .trim_start_matches("ServerScriptService/");
        watch_abs.join(fallback_sub)
    }

    pub fn process_file_change_with_config(
        &self,
        path: &Path,
        base_dir: &Path,
        config: &RovueConfig,
    ) -> Result<Option<SyncPayload>> {
        if self.is_locked(path) {
            self.unlock_path(path);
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
                    "Properties": meta.properties,
                    "Attributes": meta.attributes,
                    "Tags": meta.tags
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
            self.unlock_path(path);
            return Ok(None);
        }

        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        if filename == "init.luau" {
            let parent = path.parent().unwrap_or_else(|| Path::new("."));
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

        if filename == "meta.yaml" {
            // Deleting meta.yaml alone does not remove directory instance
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
        let dummy_config = RovueConfig::default_project("RovueProject");
        let base_dir = path.ancestors().nth(2).unwrap_or(Path::new("."));
        self.process_file_change_with_config(path, base_dir, &dummy_config)
    }
}
