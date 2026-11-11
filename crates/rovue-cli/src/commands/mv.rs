use anyhow::Result;
use colored::Colorize;
use rovue_core::naming::{apply_directory_renames, normalize_siblings};
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(src: PathBuf, dst: PathBuf, force: bool, json_mode: bool) -> Result<()> {
    if !src.exists() {
        return Err(anyhow::anyhow!("Source path does not exist"));
    }

    let src_parent = src
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(std::path::Path::to_path_buf);
    let dst_parent = dst
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(std::path::Path::to_path_buf);

    // A move that keeps the basename keeps the Roblox name, including a
    // `Name` override used for duplicate siblings. A rename makes the new
    // folder name the instance name, so the stale override has to go.
    let renaming = src.file_name() != dst.file_name();
    let moved_meta = if src.is_dir() && src.join("meta.yaml").exists() {
        MetaFile::load_from_file(&src.join("meta.yaml")).ok()
    } else {
        None
    };

    if dst.exists() && !force {
        return Err(anyhow::anyhow!(
            "Destination already exists. Use --force to overwrite."
        ));
    }

    if dst.exists() && force {
        if dst.is_dir() {
            fs::remove_dir_all(&dst)?;
        } else {
            fs::remove_file(&dst)?;
        }
    }

    fs::rename(&src, &dst)?;

    if renaming {
        if let Some(mut meta) = moved_meta {
            meta.name = None;
            meta.save_atomic(&dst.join("meta.yaml"))?;
        }
    }

    let mut renames = Vec::new();
    if let Some(parent) = src_parent {
        renames.extend(normalize_siblings(&parent)?);
    }
    if let Some(parent) = dst_parent {
        renames.extend(normalize_siblings(&parent)?);
    }
    let dst = apply_directory_renames(&dst, &renames);

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "src": src.display().to_string(),
                "dst": dst.display().to_string()
            })
        );
    } else {
        println!(
            "{} Moved {} to {}",
            "✓".green().bold(),
            src.display().to_string().bold(),
            dst.display().to_string().bold()
        );
    }

    Ok(())
}
