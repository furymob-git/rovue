pub mod builder;
pub mod config;
pub mod dom;
pub mod parser;
pub mod protocol;
pub mod reflection;
pub mod server;
pub mod sourcemap;
pub mod sync;
pub mod types;
pub mod watcher;
pub mod yaml;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum RovueError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("YAML serialization/deserialization error: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error("JSON serialization/deserialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Project configuration file not found at path: {0}")]
    ConfigNotFound(String),

    #[error("Instance metadata file missing or invalid: {0}")]
    InvalidMetaFile(String),

    #[error("Reflection error: {0}")]
    ReflectionError(String),

    #[error("Sync protocol error: {0}")]
    ProtocolError(String),

    #[error("Build error: {0}")]
    BuildError(String),

    #[error("Property '{0}' is not valid for ClassName '{1}'")]
    InvalidProperty(String, String),

    #[error("ClassName '{0}' is not a valid Roblox ClassName. Use --force to override.")]
    InvalidClassName(String),

    #[error("{0}")]
    Generic(String),
}

pub type Result<T> = std::result::Result<T, RovueError>;

#[cfg(test)]
mod tests {
    use crate::config::{RovueConfig, SyncMode};
    use crate::reflection::ReflectionEngine;
    use crate::yaml::MetaFile;
    use std::collections::BTreeMap;

    #[test]
    fn test_metafile_line1_classname_and_alphabetical_keys() {
        let mut meta = MetaFile::new("Script");
        meta.properties.insert(
            "Size".to_string(),
            serde_yaml::Value::String("10, 1, 10".to_string()),
        );
        meta.properties
            .insert("Anchored".to_string(), serde_yaml::Value::Bool(true));

        let yaml_str = meta.to_string().expect("Failed to serialize meta");
        let first_line = yaml_str.lines().next().unwrap();

        assert_eq!(first_line, "ClassName: Script");
        assert!(yaml_str.contains("  Anchored: true"));
        assert!(yaml_str.contains("  Size: 10, 1, 10"));

        let parsed = MetaFile::parse(&yaml_str).expect("Failed to parse serialized meta");
        assert_eq!(parsed.class_name, "Script");
        assert_eq!(
            parsed.properties.get("Anchored"),
            Some(&serde_yaml::Value::Bool(true))
        );
    }

    #[test]
    fn test_config_defaults() {
        let config_yaml = "name: TestGame\n";
        let config: RovueConfig =
            serde_yaml::from_str(config_yaml).expect("Failed to parse config");

        assert_eq!(config.name, "TestGame");
        assert_eq!(config.version, "0.0.0");
        assert_eq!(config.port, 7683);
        assert_eq!(config.sync_mode, SyncMode::Bidirectional);
        assert_eq!(config.effective_sync_rules().len(), 1);
        assert_eq!(config.effective_sync_rules()[0].target, "game");
    }

    #[test]
    fn test_creatable_classes_use_reflection_tags() {
        let classes = ReflectionEngine::get_creatable_classes().expect("reflection database");
        assert!(classes.iter().any(|class_name| class_name == "Folder"));
        assert!(!classes.iter().any(|class_name| class_name == "Instance"));
        assert_eq!(classes, {
            let mut sorted = classes.clone();
            sorted.sort();
            sorted.dedup();
            sorted
        });
    }

    #[test]
    fn test_reflection_schema_output() {
        let mut set_props = BTreeMap::new();
        set_props.insert("Anchored".to_string(), serde_yaml::Value::Bool(true));

        let schema_json = ReflectionEngine::get_full_schema("Part", &set_props, false);
        assert_eq!(schema_json["ClassName"], "Part");
        assert_eq!(schema_json["Properties"]["Anchored"]["edited"], true);
        assert_eq!(schema_json["Properties"]["Anchored"]["type"], "boolean");
    }

    #[test]
    fn test_script_schema_uses_enabled_and_hides_legacy_disabled() {
        let schema_json = ReflectionEngine::get_full_schema("Script", &BTreeMap::new(), false);
        assert_eq!(schema_json["Properties"]["Enabled"]["value"], true);
        assert!(schema_json["Properties"].get("Disabled").is_none());
    }
}
