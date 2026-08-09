use anyhow::Result;
use colored::Colorize;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    path: PathBuf,
    file: Option<PathBuf>,
    raw: bool,
    props: Vec<(String, String)>,
    json_mode: bool,
) -> Result<()> {
    let meta_path = path.join("meta.yaml");
    let mut meta = if meta_path.exists() {
        MetaFile::load_from_file(&meta_path)?
    } else {
        MetaFile::new("Folder")
    };

    if let Some(file_path) = file {
        let content = fs::read_to_string(&file_path)?;
        let external_meta = MetaFile::parse(&content)?;
        for (k, v) in external_meta.properties {
            meta.properties.insert(k, v);
        }
    }

    for (k, v) in props {
        let val = if raw {
            serde_yaml::Value::String(v)
        } else {
            serde_yaml::from_str(&v).unwrap_or(serde_yaml::Value::String(v))
        };
        meta.properties.insert(k, val);
    }

    meta.save_atomic(&meta_path)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "path": path.display().to_string(),
                "properties": meta.properties
            })
        );
    } else {
        println!(
            "{} Updated properties for {}",
            "✓".green().bold(),
            path.display().to_string().bold()
        );
    }

    Ok(())
}
