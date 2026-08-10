use anyhow::Result;
use colored::Colorize;
use rovue_core::reflection::ReflectionEngine;
use rovue_core::yaml::MetaFile;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::PathBuf;

pub fn execute(
    path: PathBuf,
    schema: bool,
    all: bool,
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
            all,
            Some(&dir_path),
        );
        println!("{}", serde_json::to_string_pretty(&full_schema)?);
        return Ok(());
    }

    let requested_props: Vec<String> = extra_args
        .into_iter()
        .map(|s| s.trim_start_matches('-').to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let auto_name = dir_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Root".to_string());

    let auto_parent = dir_path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "game".to_string());

    if !requested_props.is_empty() {
        if requested_props.len() == 1 {
            let prop_name = &requested_props[0];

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
                    .properties
                    .get("Name")
                    .and_then(|v| v.as_str().map(String::from))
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

        let mut res_map = Map::new();
        for prop_name in &requested_props {
            if prop_name.eq_ignore_ascii_case("ClassName") {
                res_map.insert(
                    "ClassName".to_string(),
                    Value::String(meta.class_name.clone()),
                );
                continue;
            }
            if prop_name.eq_ignore_ascii_case("Name") {
                let val = meta
                    .properties
                    .get("Name")
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or(auto_name.clone());
                res_map.insert("Name".to_string(), Value::String(val));
                continue;
            }
            if prop_name.eq_ignore_ascii_case("Parent") {
                let val = meta
                    .properties
                    .get("Parent")
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or(auto_parent.clone());
                res_map.insert("Parent".to_string(), Value::String(val));
                continue;
            }
            if let Some(val) = meta.properties.get(prop_name) {
                let json_val = serde_json::to_value(val).unwrap_or(Value::Null);
                res_map.insert(prop_name.clone(), json_val);
            }
        }

        if json_mode {
            println!("{}", serde_json::to_string_pretty(&res_map)?);
        } else {
            for (k, v) in &res_map {
                let str_val = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                println!("{}: {}", k.bold(), str_val);
            }
        }
        return Ok(());
    }

    let mut display_meta = meta.clone();
    if !display_meta.properties.contains_key("Name") {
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

    Ok(())
}
