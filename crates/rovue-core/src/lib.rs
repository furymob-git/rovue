pub mod builder;
pub mod config;
pub mod diff;
pub mod dom;
pub mod import;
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
    fn test_metafile_serializes_sequences_inline() {
        let mut meta = MetaFile::new("Frame");
        meta.properties.insert(
            "Size".to_string(),
            serde_yaml::Value::Sequence(vec![
                serde_yaml::Value::Number(0.into()),
                serde_yaml::Value::Number(0.into()),
                serde_yaml::Value::Number(1.into()),
                serde_yaml::Value::Number(0.into()),
            ]),
        );

        let yaml_str = meta.to_string().expect("Failed to serialize sequence");
        assert!(yaml_str.lines().any(|line| line == "  Size: [0, 0, 1, 0]"));

        let parsed = MetaFile::parse(&yaml_str).expect("Failed to parse inline sequence");
        assert_eq!(parsed.properties.get("Size"), meta.properties.get("Size"));
    }

    #[test]
    fn test_metafile_parse_canonicalizes_property_case() {
        let parsed =
            MetaFile::parse("ClassName: Script\nProperties:\n  enabled: false\n  Enabled: true\n")
                .expect("metadata should parse");

        assert_eq!(parsed.properties.len(), 1);
        assert_eq!(
            parsed.properties.get("Enabled"),
            Some(&serde_yaml::Value::Bool(true))
        );
        assert!(!parsed.properties.contains_key("enabled"));
    }

    #[test]
    fn test_metafile_parse_canonicalizes_inherited_archivable_property() {
        let parsed = MetaFile::parse(
            "ClassName: Decal\nProperties:\n  archivable: false\n  ColorMap: rbxassetid://7072716775\n",
        )
        .expect("metadata should parse");

        assert_eq!(
            ReflectionEngine::canonicalize_property_name("Decal", "archivable"),
            "Archivable"
        );
        assert_eq!(
            parsed.properties.get("Archivable"),
            Some(&serde_yaml::Value::Bool(false))
        );
        assert!(!parsed.properties.contains_key("archivable"));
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
        assert_eq!(config.effective_sync_rules().len(), 13);
        assert_eq!(config.effective_sync_rules()[0].target, "Workspace");
        assert!(config
            .effective_sync_rules()
            .iter()
            .any(|r| r.target == "ReplicatedStorage"));

        let empty_sync_yaml = "name: TestGame\nsync: []\n";
        let empty_config: RovueConfig =
            serde_yaml::from_str(empty_sync_yaml).expect("Failed to parse empty sync config");
        assert_eq!(empty_config.effective_sync_rules().len(), 0);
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
    fn test_property_upsert_removes_case_only_duplicates() {
        let mut properties = BTreeMap::new();
        properties.insert("Enabled".to_string(), serde_yaml::Value::Bool(true));
        properties.insert("enabled".to_string(), serde_yaml::Value::Bool(true));

        ReflectionEngine::upsert_property(
            "Script",
            &mut properties,
            "ENABLED",
            serde_yaml::Value::Bool(false),
            false,
        )
        .expect("Enabled should be canonicalized from reflection");

        assert_eq!(properties.len(), 1);
        assert_eq!(
            properties.get("Enabled"),
            Some(&serde_yaml::Value::Bool(false))
        );
        assert!(!properties.contains_key("enabled"));
    }

    #[test]
    fn test_script_schema_uses_enabled_and_hides_legacy_disabled() {
        let schema_json = ReflectionEngine::get_full_schema("Script", &BTreeMap::new(), false);
        assert_eq!(schema_json["Properties"]["Enabled"]["value"], true);
        assert!(schema_json["Properties"].get("Disabled").is_none());
    }

    #[test]
    fn test_legacy_script_disabled_property_normalizes_to_enabled() {
        let (key, value) = ReflectionEngine::normalize_script_property(
            "Script",
            "Disabled",
            &serde_json::json!(false),
        );
        assert_eq!(key, "Enabled");
        assert_eq!(value, serde_json::json!(true));
    }

    #[test]
    fn test_legacy_script_property_is_normalized_when_loading_yaml() {
        let parsed = MetaFile::parse(
            "ClassName: Script\nProperties:\n  Disabled: false\n  RunContext: Plugin\n",
        )
        .expect("metadata should parse");

        assert_eq!(
            parsed.properties.get("Enabled"),
            Some(&serde_yaml::Value::Bool(true))
        );
        assert!(!parsed.properties.contains_key("Disabled"));
    }

    #[test]
    fn test_decal_schema_uses_editable_content_and_vector_types() {
        let schema_json = ReflectionEngine::get_full_schema("Decal", &BTreeMap::new(), false);
        let properties = &schema_json["Properties"];

        assert_eq!(properties["ColorMap"]["type"], "ContentId");
        assert_eq!(properties["ColorMapContent"]["type"], "ContentId");
        assert_eq!(properties["UVOffset"]["type"], "Vector2");
        assert_eq!(properties["UVScale"]["type"], "Vector2");
        assert_eq!(properties["Color3"]["value"], "#FFFFFF");
        assert_eq!(properties["ColorMapContent"]["value"], "");
        assert_eq!(properties["TexturePack"]["value"], "");
        assert!(!properties["ColorMap"]["value"]
            .to_string()
            .contains("ContentId {"));
        assert!(!properties["TexturePack"]["value"]
            .to_string()
            .contains("ContentId {"));
    }
}
