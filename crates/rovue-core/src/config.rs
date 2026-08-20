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
        match s.to_lowercase().replace(['-', '_'], "").as_str() {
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
    #[serde(default = "default_root")]
    pub root: PathBuf,
    #[serde(default = "default_port", skip_serializing_if = "is_default_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub place_id: u64,
    #[serde(default, skip_serializing_if = "is_default_sync_mode")]
    pub sync_mode: SyncMode,
    #[serde(default, skip_serializing_if = "is_default_priority")]
    pub priority: PriorityOption,
    #[serde(
        default = "default_true",
        skip_serializing_if = "is_true",
        alias = "include_roots",
        alias = "sync_roots",
        alias = "syncRoots",
        alias = "sync_containers"
    )]
    pub sync_roots: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<Vec<SyncRule>>,
}

fn default_true() -> bool {
    true
}

fn is_true(val: &bool) -> bool {
    *val
}

fn default_name() -> String {
    "RovueProject".to_string()
}

fn default_version() -> String {
    "0.0.0".to_string()
}

fn default_root() -> PathBuf {
    PathBuf::from("src")
}

fn default_port() -> u16 {
    7683
}

fn is_default_port(port: &u16) -> bool {
    *port == 7683
}

fn is_zero_u64(val: &u64) -> bool {
    *val == 0
}

fn is_default_sync_mode(mode: &SyncMode) -> bool {
    *mode == SyncMode::Bidirectional
}

fn is_default_priority(priority: &PriorityOption) -> bool {
    *priority == PriorityOption::Ask
}

pub fn default_service_sync_rules(root: &Path) -> Vec<SyncRule> {
    let services = [
        "Workspace",
        "Lighting",
        "MaterialService",
        "ReplicatedFirst",
        "ReplicatedStorage",
        "ServerScriptService",
        "ServerStorage",
        "StarterGui",
        "StarterPack",
        "StarterPlayer",
        "Teams",
        "SoundService",
        "Players",
    ];

    services
        .iter()
        .map(|service| {
            let src_path = if root == Path::new(".") || root.as_os_str().is_empty() {
                PathBuf::from(service)
            } else {
                root.join(service)
            };
            SyncRule {
                name: Some(service.to_string()),
                src: src_path,
                target: service.to_string(),
            }
        })
        .collect()
}

impl RovueConfig {
    pub fn default_project(name: &str) -> Self {
        Self {
            name: name.to_string(),
            version: "0.0.0".to_string(),
            root: PathBuf::from("src"),
            port: 7683,
            place_id: 0,
            sync_mode: SyncMode::Bidirectional,
            priority: PriorityOption::Ask,
            sync_roots: true,
            sync: None,
        }
    }

    pub fn minimal_project(name: &str) -> Self {
        Self {
            name: name.to_string(),
            version: "0.0.0".to_string(),
            root: PathBuf::from("src"),
            port: 7683,
            place_id: 0,
            sync_mode: SyncMode::Bidirectional,
            priority: PriorityOption::Ask,
            sync_roots: true,
            sync: Some(vec![SyncRule {
                name: None,
                src: PathBuf::from("src"),
                target: "ReplicatedStorage".to_string(),
            }]),
        }
    }

    pub fn effective_sync_rules(&self) -> Vec<SyncRule> {
        match &self.sync {
            Some(rules) => rules.clone(),
            None => default_service_sync_rules(&self.root),
        }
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

        Err(RovueError::ConfigNotFound(dir.display().to_string()))
    }

    pub fn to_yaml_string(&self) -> Result<String> {
        let content = serde_yaml::to_string(self)?;
        let mut formatted = Vec::new();
        let lines: Vec<&str> = content.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if i > 0
                && (line.starts_with("root:")
                    || line.starts_with("sync:")
                    || line.starts_with("port:")
                    || line.starts_with("sync_mode:")
                    || line.starts_with("priority:"))
            {
                if !formatted.last().map_or(true, |l: &&str| l.is_empty()) {
                    formatted.push("");
                }
            }
            formatted.push(line);
        }
        let mut result = formatted.join("\n");
        result.push('\n');
        Ok(result)
    }

    pub fn save_to_dir(&self, dir: &Path) -> Result<()> {
        let config_path = dir.join("rovue.yaml");
        let content = self.to_yaml_string()?;
        fs::write(config_path, content)?;
        Ok(())
    }
}
