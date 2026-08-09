use anyhow::Result;
use colored::Colorize;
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
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "Source path does not exist" })
            );
        } else {
            eprintln!("{} Source path does not exist", "Error:".red().bold());
        }
        return Ok(());
    }

    let final_dst = if let Some(ref new_name) = name {
        dst.join(new_name)
    } else {
        dst
    };

    if final_dst.exists() && !force {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "Destination path already exists" })
            );
        } else {
            eprintln!(
                "{} Destination path already exists",
                "Error:".red().bold()
            );
        }
        return Ok(());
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
