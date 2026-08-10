use anyhow::Result;
use colored::Colorize;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::path::PathBuf;

pub fn execute(path: PathBuf, properties: Vec<String>, json_mode: bool) -> Result<()> {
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
    let mut removed = Vec::new();

    for prop in properties {
        if meta.properties.remove(&prop).is_some() {
            removed.push(prop);
        }
    }

    meta.save_atomic(&meta_path)?;

    if json_mode {
        println!(
            "{}",
            json!({ "status": "success", "resetProperties": removed })
        );
    } else {
        println!(
            "{} Reset {} properties on {}",
            "✓".green().bold(),
            removed.len(),
            path.display()
        );
    }

    Ok(())
}
