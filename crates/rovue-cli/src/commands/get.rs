use anyhow::Result;
use colored::Colorize;
use rovue_core::reflection::{ReflectionEngine, SchemaOptions, SchemaTab};
use rovue_core::yaml::MetaFile;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::PathBuf;

pub fn execute(
    path: PathBuf,
    schema: bool,
    all: bool,
    serialization_aliases: bool,
    _yaml_format: bool,
    extra_args: Vec<String>,
    json_mode: bool,
) -> Result<()> {
    let dir_path = if path.file_name().and_then(|s| s.to_str()) == Some("meta.yaml") {
        path.parent().unwrap_or(&path).to_path_buf()
    } else {
        path.clone()
    };

    let meta_path = dir_path.join("meta.yaml");

    let meta = if meta_path.exists() {
        MetaFile::load_from_file(&meta_path)?
    } else {
        MetaFile::new("Folder")
    };

    if schema {
        let full_schema = ReflectionEngine::get_full_schema_for_path(
            &meta.class_name,
            &meta.properties,
            SchemaOptions {
                tab: if all {
                    SchemaTab::All
                } else {
                    SchemaTab::General
                },
                // `--all` is Studio's All tab: same rows, flat order. Only the
                // debug alias view reaches for rows Studio never shows.
                include_hidden: serialization_aliases,
                include_aliases: serialization_aliases,
            },
            Some(&dir_path),
            meta.name.as_deref(),
        );
        println!("{}", serde_json::to_string_pretty(&full_schema)?);
        return Ok(());
    }

    let query = crate::args::ParsedTargetArgs::parse(extra_args);

    let auto_name = meta.name.clone().unwrap_or_else(|| {
        dir_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Root".to_string())
    });

    let auto_parent = dir_path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "game".to_string());

    if !query.has_any_query() {
        let mut display_meta = meta.clone();
        if display_meta.name.is_none() && !display_meta.properties.contains_key("Name") {
            display_meta
                .properties
                .insert("Name".to_string(), serde_yaml::Value::String(auto_name));
        }
        if !display_meta.properties.contains_key("Parent") {
            display_meta
                .properties
                .insert("Parent".to_string(), serde_yaml::Value::String(auto_parent));
        }

        if json_mode {
            println!("{}", serde_json::to_string_pretty(&display_meta)?);
        } else {
            println!("{}", display_meta.to_string()?);
        }
        return Ok(());
    }

    if query.total_targets_count() == 1 {
        if let Some(prop_name) = query.properties.first() {
            if prop_name.eq_ignore_ascii_case("ClassName") {
                if json_mode {
                    println!("{}", json!({ "ClassName": meta.class_name }));
                } else {
                    println!("{}", meta.class_name);
                }
                return Ok(());
            }
            if prop_name.eq_ignore_ascii_case("Name") {
                let name_val = meta
                    .name
                    .clone()
                    .or_else(|| {
                        meta.properties
                            .get("Name")
                            .and_then(|value| value.as_str().map(String::from))
                    })
                    .unwrap_or(auto_name);
                if json_mode {
                    println!("{}", json!({ "Name": name_val }));
                } else {
                    println!("{}", name_val);
                }
                return Ok(());
            }
            if prop_name.eq_ignore_ascii_case("Parent") {
                let parent_val = meta
                    .properties
                    .get("Parent")
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or(auto_parent);
                if json_mode {
                    println!("{}", json!({ "Parent": parent_val }));
                } else {
                    println!("{}", parent_val);
                }
                return Ok(());
            }
            if prop_name.eq_ignore_ascii_case("Source") {
                let init_path = dir_path.join("init.luau");
                let source_val = if init_path.exists() {
                    fs::read_to_string(init_path).unwrap_or_default()
                } else {
                    "".to_string()
                };
                if json_mode {
                    println!("{}", json!({ "Source": source_val }));
                } else {
                    println!("{}", source_val);
                }
                return Ok(());
            }

            let val_opt = meta.properties.get(prop_name);
            if json_mode {
                println!("{}", json!({ "property": prop_name, "value": val_opt }));
            } else if let Some(val) = val_opt {
                let str_val = match val {
                    serde_yaml::Value::String(s) => s.clone(),
                    serde_yaml::Value::Bool(b) => b.to_string(),
                    serde_yaml::Value::Number(n) => n.to_string(),
                    other => serde_yaml::to_string(other)?.trim().to_string(),
                };
                println!("{}", str_val);
            } else {
                eprintln!(
                    "{} Property '{}' is not set in meta.yaml",
                    "Warning:".yellow().bold(),
                    prop_name
                );
            }
            return Ok(());
        }

        if let Some(attr_name) = query.attributes.first() {
            let attr_val = meta
                .attributes
                .as_ref()
                .and_then(|attrs| attrs.get(attr_name));
            if json_mode {
                println!("{}", json!({ "attribute": attr_name, "value": attr_val }));
            } else if let Some(val) = attr_val {
                let str_val = match val {
                    serde_yaml::Value::String(s) => s.clone(),
                    serde_yaml::Value::Bool(b) => b.to_string(),
                    serde_yaml::Value::Number(n) => n.to_string(),
                    other => serde_yaml::to_string(other)?.trim().to_string(),
                };
                println!("{}", str_val);
            } else {
                eprintln!(
                    "{} Attribute '{}' is not set in meta.yaml",
                    "Warning:".yellow().bold(),
                    attr_name
                );
            }
            return Ok(());
        }

        if let Some(tag_name) = query.tags.first() {
            let has_tag = meta
                .tags
                .as_ref()
                .is_some_and(|tags| tags.contains(tag_name));
            if json_mode {
                println!("{}", json!({ "tag": tag_name, "present": has_tag }));
            } else {
                println!("{}", has_tag);
            }
            return Ok(());
        }

        if query.all_attributes {
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&meta.attributes.unwrap_or_default())?
                );
            } else if let Some(ref attrs) = meta.attributes {
                for (k, v) in attrs {
                    println!("{}: {:?}", k.bold(), v);
                }
            }
            return Ok(());
        }

        if query.all_tags {
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&meta.tags.unwrap_or_default())?
                );
            } else if let Some(ref tags) = meta.tags {
                for tag in tags {
                    println!("{}", tag);
                }
            }
            return Ok(());
        }
    }

    // Multi-item response
    let mut res_map = Map::new();

    if query.all_properties {
        res_map.insert(
            "Properties".to_string(),
            serde_json::to_value(&meta.properties).unwrap_or(Value::Null),
        );
    } else if !query.properties.is_empty() {
        let mut prop_map = Map::new();
        for prop_name in &query.properties {
            if let Some(val) = meta.properties.get(prop_name) {
                prop_map.insert(
                    prop_name.clone(),
                    serde_json::to_value(val).unwrap_or(Value::Null),
                );
            }
        }
        res_map.insert("Properties".to_string(), Value::Object(prop_map));
    }

    if query.all_attributes {
        res_map.insert(
            "Attributes".to_string(),
            serde_json::to_value(meta.attributes.unwrap_or_default()).unwrap_or(Value::Null),
        );
    } else if !query.attributes.is_empty() {
        let mut attr_map = Map::new();
        if let Some(ref attrs) = meta.attributes {
            for attr_name in &query.attributes {
                if let Some(val) = attrs.get(attr_name) {
                    attr_map.insert(
                        attr_name.clone(),
                        serde_json::to_value(val).unwrap_or(Value::Null),
                    );
                }
            }
        }
        res_map.insert("Attributes".to_string(), Value::Object(attr_map));
    }

    if query.all_tags {
        res_map.insert(
            "Tags".to_string(),
            serde_json::to_value(meta.tags.unwrap_or_default()).unwrap_or(Value::Null),
        );
    } else if !query.tags.is_empty() {
        let mut matching_tags = Vec::new();
        if let Some(ref tags) = meta.tags {
            for tag_name in &query.tags {
                if tags.contains(tag_name) {
                    matching_tags.push(tag_name.clone());
                }
            }
        }
        res_map.insert(
            "Tags".to_string(),
            serde_json::to_value(matching_tags).unwrap_or(Value::Null),
        );
    }

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&res_map)?);
    } else {
        for (section, content) in &res_map {
            println!("{}: {}", section.bold(), content);
        }
    }

    Ok(())
}
