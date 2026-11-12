use anyhow::Result;
use rovue_core::reflection::{ReflectionEngine, SchemaOptions, SchemaTab};
use rovue_core::schema::{config_schema, meta_schema};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Reads `ClassName:` out of a meta.yaml without failing on a malformed file:
/// completion has to keep working while the user is mid-edit.
fn class_name_from_meta(path: &PathBuf) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return "Folder".to_string();
    };
    let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(&text) else {
        return "Folder".to_string();
    };
    value
        .get("ClassName")
        .and_then(serde_yaml::Value::as_str)
        .map(str::trim)
        .filter(|class| !class.is_empty())
        .unwrap_or("Folder")
        .to_string()
}

fn emit(document: Value, output: Option<PathBuf>) -> Result<()> {
    let text = serde_json::to_string_pretty(&document)?;
    match output {
        Some(path) => {
            std::fs::write(&path, format!("{text}\n"))?;
            println!("✓ Wrote {}", path.display());
        }
        None => println!("{text}"),
    }
    Ok(())
}

/// The `meta.yaml` schema plus each property's enum `options`.
///
/// `meta_schema` deliberately drops options, but the editor needs them to
/// complete a value position. They are read back from the same reflection
/// snapshot `get --schema` exposes, so completion can never offer a value
/// Studio would reject. Non-enum properties gain no `options` key at all.
fn meta_schema_with_options(class_name: &str) -> Result<Value> {
    let mut schema = meta_schema(class_name)?;

    let full = ReflectionEngine::get_full_schema_for_path(
        class_name,
        &BTreeMap::new(),
        SchemaOptions {
            tab: SchemaTab::All,
            include_hidden: true,
            include_aliases: false,
        },
        None,
        None,
    );
    let Some(full_properties) = full.get("Properties").and_then(Value::as_object) else {
        return Ok(schema);
    };
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return Ok(schema);
    };

    for (name, property) in properties.iter_mut() {
        let options = full_properties
            .get(name)
            .and_then(|info| info.get("options"))
            .and_then(Value::as_array)
            .filter(|options| !options.is_empty());
        if let (Some(options), Some(object)) = (options, property.as_object_mut()) {
            object.insert("options".to_string(), Value::Array(options.clone()));
        }
    }

    Ok(schema)
}

pub fn execute(
    config: bool,
    meta: Option<String>,
    meta_file: Option<PathBuf>,
    output: Option<PathBuf>,
    json_mode: bool,
) -> Result<()> {
    // `schema` output is JSON by nature, with or without the global --json flag.
    let _ = json_mode;

    if config {
        return emit(config_schema(), output);
    }

    if let Some(class_name) = meta {
        return emit(meta_schema_with_options(&class_name)?, output);
    }

    if let Some(path) = meta_file {
        let class_name = class_name_from_meta(&path);
        return emit(meta_schema_with_options(&class_name)?, output);
    }

    anyhow::bail!(
        "schema requires --config, --meta <CLASS> or --meta-file <PATH>. Example: `rovue schema --config`"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_properties_carry_their_options() {
        let schema = meta_schema_with_options("Part").expect("reflection database");
        let options = schema["properties"]["Shape"]["options"]
            .as_array()
            .expect("Part.Shape is enum-typed and must expose its options");
        assert!(!options.is_empty(), "Shape should list its enum items");
        assert!(options.iter().all(Value::is_string));
        // A boolean is not an enum: the editor falls back to true/false itself,
        // so the schema must not pretend it has option strings.
        assert!(schema["properties"]["Anchored"].get("options").is_none());
    }
}
