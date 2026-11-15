use crate::reflection::ReflectionEngine;
use crate::{Result, RovueError};
use serde::{Deserialize, Serialize};
use serde_yaml::Value as YamlValue;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Rojo's hand-written model format: a `*.model.json` file.
///
/// ```json
/// {
///   "ClassName": "Folder",
///   "Children": [{ "Name": "RootPart", "ClassName": "Part" }]
/// }
/// ```
///
/// Rojo names the root instance after the file (`Foo.model.json` becomes
/// `Foo`) and ignores a top-level `Name`, so [`read_json_model`] drops it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonModelNode {
    #[serde(alias = "Name", default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    #[serde(alias = "ClassName")]
    pub class_name: String,

    #[serde(
        alias = "Properties",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub properties: BTreeMap<String, YamlValue>,

    /// Attributes are lowercase-only in Rojo's format.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, YamlValue>,

    #[serde(alias = "Children", default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<JsonModelNode>,
}

impl JsonModelNode {
    /// The child name, defaulting to the class like Rojo does.
    pub fn effective_name(&self) -> &str {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.class_name)
    }
}

/// Whether `path` is a JSON model. Extension matching is case-insensitive
/// because Windows hands back the spelling the user typed.
pub fn is_json_model(path: &Path) -> bool {
    path.file_name()
        .map(|name| {
            name.to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".model.json")
        })
        .unwrap_or(false)
}

/// `Foo.model.json` names its instance `Foo`.
pub fn instance_name(path: &Path) -> String {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let lower = file_name.to_ascii_lowercase();
    match lower.strip_suffix(".model.json") {
        Some(stem) => file_name[..stem.len()].to_string(),
        None => file_name,
    }
}

/// Read and validate a `.model.json`.
///
/// Class and property names go through the reflection database, like the meta
/// files do, so a typo fails at import time instead of building an instance
/// Studio silently drops.
pub fn read_json_model(path: &Path) -> Result<JsonModelNode> {
    let text = fs::read_to_string(path)?;
    let mut node: JsonModelNode = serde_json::from_str(&text).map_err(|error| {
        RovueError::Generic(format!(
            "File is not a valid JSON model: {}: {}",
            path.display(),
            error
        ))
    })?;

    // The file name is the root instance name; Rojo warns and ignores a
    // top-level one, so keeping it would only create a name mismatch later.
    node.name = None;
    validate(&mut node, path)?;
    Ok(node)
}

fn validate(node: &mut JsonModelNode, path: &Path) -> Result<()> {
    node.class_name =
        ReflectionEngine::validate_and_canonicalize_class_name(&node.class_name, false).map_err(
            |error| {
                RovueError::Generic(format!(
                    "Invalid class '{}' in '{}': {}",
                    node.class_name,
                    path.display(),
                    error
                ))
            },
        )?;

    let mut canonical = BTreeMap::new();
    for (key, value) in std::mem::take(&mut node.properties) {
        let name =
            ReflectionEngine::validate_and_canonicalize_property(&node.class_name, &key, false)
                .map_err(|error| {
                    RovueError::Generic(format!(
                        "Invalid property '{}' for '{}' in '{}': {}",
                        key,
                        node.class_name,
                        path.display(),
                        error
                    ))
                })?;
        canonical.insert(name, value);
    }
    node.properties = canonical;

    for child in &mut node.children {
        validate(child, path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn write_model(name: &str, contents: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let temp = tempdir().unwrap();
        let path = temp.path().join(name);
        fs::write(&path, contents).unwrap();
        (temp, path)
    }

    #[test]
    fn the_documented_uppercase_form_is_accepted() {
        let (_temp, path) = write_model(
            "My Cool Model.model.json",
            r#"{
              "ClassName": "Folder",
              "Children": [
                { "Name": "RootPart", "ClassName": "Part", "Properties": { "Size": [4, 4, 4] } },
                { "Name": "SendMoney", "ClassName": "RemoteEvent" }
              ]
            }"#,
        );

        let model = read_json_model(&path).expect("model");
        assert_eq!(model.class_name, "Folder");
        assert_eq!(model.children.len(), 2);
        assert_eq!(model.children[0].effective_name(), "RootPart");
        assert_eq!(
            model.children[0].properties.get("Size"),
            Some(&serde_yaml::Value::Sequence(vec![
                serde_yaml::Value::Number(4.into()),
                serde_yaml::Value::Number(4.into()),
                serde_yaml::Value::Number(4.into()),
            ]))
        );
        assert_eq!(instance_name(&path), "My Cool Model");
    }

    #[test]
    fn the_camel_case_form_and_the_class_name_default_are_supported() {
        let (_temp, path) = write_model(
            "foo.model.json",
            r#"{ "className": "IntValue", "properties": { "Value": 5 },
                 "children": [{ "className": "StringValue" }] }"#,
        );

        let model = read_json_model(&path).expect("model");
        assert_eq!(model.class_name, "IntValue");
        assert_eq!(model.children[0].effective_name(), "StringValue");
    }

    #[test]
    fn a_top_level_name_is_ignored_like_rojo_does() {
        let (_temp, path) = write_model(
            "bar.model.json",
            r#"{ "Name": "NotTheName", "ClassName": "Folder" }"#,
        );

        let model = read_json_model(&path).expect("model");
        assert_eq!(model.name, None);
        assert_eq!(instance_name(&path), "bar");
    }

    #[test]
    fn an_unknown_property_is_reported_with_the_file_name() {
        let (_temp, path) = write_model(
            "bad.model.json",
            r#"{ "ClassName": "Part", "Properties": { "NotAProperty": 1 } }"#,
        );

        let error = read_json_model(&path).expect_err("refuses the typo");
        assert!(error.to_string().contains("bad.model.json"));
    }
}
