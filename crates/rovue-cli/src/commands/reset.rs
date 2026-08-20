use anyhow::Result;
use colored::Colorize;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::path::PathBuf;

pub fn execute(path: PathBuf, args: Vec<String>, json_mode: bool) -> Result<()> {
    let meta_path = path.join("meta.yaml");
    if !meta_path.exists() {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "meta.yaml not found" })
            );
        } else {
            eprintln!(
                "{} meta.yaml not found at {}",
                "Error:".red().bold(),
                path.display()
            );
        }
        return Ok(());
    }

    let mut meta = MetaFile::load_from_file(&meta_path)?;
    let targets = crate::args::ParsedTargetArgs::parse(args);

    let mut removed_props = Vec::new();
    if targets.all_properties {
        for (k, _) in meta.properties.clone() {
            removed_props.push(k);
        }
        meta.properties.clear();
    } else {
        for prop in targets.properties {
            if meta.properties.remove(&prop).is_some() {
                removed_props.push(prop);
            }
        }
    }

    let mut removed_attrs = Vec::new();
    if targets.all_attributes {
        if let Some(attrs) = meta.attributes.take() {
            removed_attrs.extend(attrs.into_keys());
        }
    } else if let Some(ref mut attrs) = meta.attributes {
        for attr in targets.attributes {
            if attrs.remove(&attr).is_some() {
                removed_attrs.push(attr);
            }
        }
        if attrs.is_empty() {
            meta.attributes = None;
        }
    }

    let mut removed_tags = Vec::new();
    if targets.all_tags {
        if let Some(tags) = meta.tags.take() {
            removed_tags.extend(tags);
        }
    } else if let Some(ref mut tags) = meta.tags {
        for tag in targets.tags {
            if let Some(pos) = tags.iter().position(|t| t == &tag) {
                tags.remove(pos);
                removed_tags.push(tag);
            }
        }
        if tags.is_empty() {
            meta.tags = None;
        }
    }

    meta.save_atomic(&meta_path)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "resetProperties": removed_props,
                "resetAttributes": removed_attrs,
                "resetTags": removed_tags
            })
        );
    } else {
        let total = removed_props.len() + removed_attrs.len() + removed_tags.len();
        println!(
            "{} Reset {} item(s) on {}",
            "✓".green().bold(),
            total,
            path.display().to_string().bold()
        );
    }

    Ok(())
}
