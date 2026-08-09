use crate::protocol::{SyncAction, SyncPayload};
use crate::yaml::MetaFile;
use crate::{Result, RovueError};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct SyncEngine {
    echo_suppression: Arc<Mutex<HashSet<PathBuf>>>,
}

impl SyncEngine {
    pub fn new() -> Self {
        Self {
            echo_suppression: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn lock_path(&self, path: &Path) {
        if let Ok(mut set) = self.echo_suppression.lock() {
            set.insert(path.to_path_buf());
        }
    }

    pub fn is_locked(&self, path: &Path) -> bool {
        if let Ok(set) = self.echo_suppression.lock() {
            set.contains(path)
        } else {
            false
        }
    }

    pub fn unlock_path(&self, path: &Path) {
        if let Ok(mut set) = self.echo_suppression.lock() {
            set.remove(path);
        }
    }

    pub fn process_file_change(&self, path: &Path) -> Result<Option<SyncPayload>> {
        if self.is_locked(path) {
            self.unlock_path(path);
            return Ok(None);
        }

        let filename = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        let parent = path.parent().unwrap_or_else(|| Path::new("."));

        if filename == "init.luau" {
            let content = fs::read_to_string(path)?;
            let payload = SyncPayload::new(
                SyncAction::UpdateScript,
                json!({
                    "path": parent.display().to_string(),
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
                    "path": parent.display().to_string(),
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
}
