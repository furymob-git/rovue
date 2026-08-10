use crate::{Result, RovueError};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum SyncMode {
    #[default]
    Bidirectional,
    ToStudio,
    ToDisk,
    Manual,
}

impl std::str::FromStr for SyncMode {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().replace('-', "").replace('_', "").as_str() {
            "bidirectional" | "bi" | "both" => Ok(SyncMode::Bidirectional),
            "tostudio" | "studio" => Ok(SyncMode::ToStudio),
            "todisk" | "disk" => Ok(SyncMode::ToDisk),
            "manual" => Ok(SyncMode::Manual),
            _ => Err(format!(
                "Unknown sync mode '{}'. Valid modes: bidirectional, toStudio, toDisk, manual",
                s
            )),
        }
    }
}

impl std::fmt::Display for SyncMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncMode::Bidirectional => write!(f, "bidirectional"),
            SyncMode::ToStudio => write!(f, "toStudio"),
            SyncMode::ToDisk => write!(f, "toDisk"),
            SyncMode::Manual => write!(f, "manual"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum PriorityOption {
    Disk,
    Studio,
    #[default]
    Ask,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(alias = "path")]
    pub src: PathBuf,
    #[serde(alias = "roblox")]
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RovueConfig {
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub place_id: u64,
    #[serde(default)]
    pub sync_mode: SyncMode,
    #[serde(default)]
    pub priority: PriorityOption,
    #[serde(default = "default_sync_rules")]
    pub sync: Option<Vec<SyncRule>>,
}

fn default_name() -> String {
    "RovueProject".to_string()
}

fn default_version() -> String {
    "0.0.0".to_string()
}

fn default_port() -> u16 {
    7683
}

fn default_sync_rules() -> Option<Vec<SyncRule>> {
    Some(vec![SyncRule {
        name: None,
        src: PathBuf::from("."),
        target: "game".to_string(),
    }])
}

impl RovueConfig {
    pub fn default_project(name: &str) -> Self {
        Self {
            name: name.to_string(),
            version: "0.0.0".to_string(),
            port: 7683,
            place_id: 0,
            sync_mode: SyncMode::Bidirectional,
            priority: PriorityOption::Ask,
            sync: default_sync_rules(),
        }
    }

    pub fn minimal_project(name: &str) -> Self {
        Self {
            name: name.to_string(),
            version: "0.0.0".to_string(),
            port: 7683,
            place_id: 0,
            sync_mode: SyncMode::Bidirectional,
            priority: PriorityOption::Ask,
            sync: Some(vec![SyncRule {
                name: None,
                src: PathBuf::from("src"),
                target: "ReplicatedStorage".to_string(),
            }]),
        }
    }

    pub fn effective_sync_rules(&self) -> Vec<SyncRule> {
        self.sync.clone().unwrap_or_default()
    }

    pub fn load_from_dir(dir: &Path) -> Result<Self> {
        let yaml_path = dir.join("rovue.yaml");
        if yaml_path.exists() {
            let content = fs::read_to_string(&yaml_path)?;
            let config: RovueConfig = serde_yaml::from_str(&content)?;
            return Ok(config);
        }

        let json_path = dir.join("rovue.json");
        if json_path.exists() {
            let content = fs::read_to_string(&json_path)?;
            let config: RovueConfig = serde_json::from_str(&content)?;
            return Ok(config);
        }

        Err(RovueError::ConfigNotFound(
            dir.display().to_string(),
        ))
    }

    pub fn save_to_dir(&self, dir: &Path) -> Result<()> {
        let config_path = dir.join("rovue.yaml");
        let content = serde_yaml::to_string(self)?;
        fs::write(config_path, content)?;
        Ok(())
    }
}
