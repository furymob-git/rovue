use anyhow::Result;
use colored::Colorize;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    src: PathBuf,
    dst: PathBuf,
    force: bool,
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

    if dst.exists() && !force {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "Destination already exists. Use --force to overwrite." })
            );
        } else {
            eprintln!(
                "{} Destination already exists. Use --force to overwrite.",
                "Error:".red().bold()
            );
        }
        return Ok(());
    }

    if dst.exists() && force {
        if dst.is_dir() {
            fs::remove_dir_all(&dst)?;
        } else {
            fs::remove_file(&dst)?;
        }
    }

    fs::rename(&src, &dst)?;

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
