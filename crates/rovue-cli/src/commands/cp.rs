use anyhow::Result;
use colored::Colorize;
use rovue_core::naming::{apply_directory_renames, normalize_siblings};
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use walkdir::WalkDir;

pub fn execute(
    src: PathBuf,
    dst: PathBuf,
    force: bool,
    name: Option<String>,
    json_mode: bool,
) -> Result<()> {
    if !src.exists() {
        return Err(anyhow::anyhow!("Source path does not exist"));
    }

    let final_dst = if let Some(ref new_name) = name {
        dst.join(new_name)
    } else {
        dst
    };
    let renaming = src.file_name() != final_dst.file_name();

    if final_dst.exists() && !force {
        return Err(anyhow::anyhow!("Destination path already exists"));
    }

    if src.is_dir() {
        for entry in WalkDir::new(&src).into_iter().filter_map(|e| e.ok()) {
            let relative = entry.path().strip_prefix(&src)?;
            let target_path = final_dst.join(relative);

            if entry.file_type().is_dir() {
                fs::create_dir_all(&target_path)?;
            } else {
                if let Some(p) = target_path.parent() {
                    fs::create_dir_all(p)?;
                }
                fs::copy(entry.path(), &target_path)?;
            }
        }
    } else {
        if let Some(p) = final_dst.parent() {
            fs::create_dir_all(p)?;
        }
        fs::copy(&src, &final_dst)?;
    }

    if renaming && final_dst.is_dir() && final_dst.join("meta.yaml").exists() {
        if let Ok(mut meta) = MetaFile::load_from_file(&final_dst.join("meta.yaml")) {
            meta.name = None;
            meta.save_atomic(&final_dst.join("meta.yaml"))?;
        }
    }

    let renames = match final_dst
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        Some(parent) => normalize_siblings(parent)?,
        None => Vec::new(),
    };
    let final_dst = apply_directory_renames(&final_dst, &renames);

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "src": src.display().to_string(),
                "dst": final_dst.display().to_string()
            })
        );
    } else {
        println!(
            "{} Copied {} to {}",
            "✓".green().bold(),
            src.display().to_string().bold(),
            final_dst.display().to_string().bold()
        );
    }

    Ok(())
}
