use anyhow::Result;
use colored::Colorize;
use rovue_core::reflection::ReflectionEngine;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::path::PathBuf;

pub fn execute(
    path: PathBuf,
    property: Option<String>,
    schema: bool,
    all: bool,
    yaml_format: bool,
    json_mode: bool,
) -> Result<()> {
    let meta_path = path.join("meta.yaml");
    let meta = if meta_path.exists() {
        MetaFile::load_from_file(&meta_path)?
    } else {
        MetaFile::new("Folder")
    };

    if schema {
        let full_schema = ReflectionEngine::get_full_schema(&meta.class_name, &meta.properties);
        println!("{}", serde_json::to_string_pretty(&full_schema)?);
        return Ok(());
    }

    if let Some(prop_name) = property {
        let val = meta.properties.get(&prop_name);
        if json_mode {
            println!("{}", json!({ "property": prop_name, "value": val }));
        } else {
            println!("{}: {:?}", prop_name.bold(), val);
        }
        return Ok(());
    }

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&meta)?);
    } else if yaml_format {
        println!("{}", meta.to_string()?);
    } else {
        println!("{}", serde_json::to_string_pretty(&meta)?);
    }

    Ok(())
}
