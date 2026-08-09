use anyhow::Result;
use colored::Colorize;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    path: PathBuf,
    _force: bool,
    dry_run: bool,
    json_mode: bool,
) -> Result<()> {
    if !path.exists() {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "Target path does not exist" })
            );
        } else {
            eprintln!("{} Target path does not exist", "Error:".red().bold());
        }
        return Ok(());
    }

    if dry_run {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "dry_run", "wouldRemove": path.display().to_string() })
            );
        } else {
            println!(
                "{} [Dry Run] Would remove {}",
                "ℹ".yellow().bold(),
                path.display()
            );
        }
        return Ok(());
    }

    if path.is_dir() {
        fs::remove_dir_all(&path)?;
    } else {
        fs::remove_file(&path)?;
    }

    if json_mode {
        println!(
            "{}",
            json!({ "status": "success", "removed": path.display().to_string() })
        );
    } else {
        println!(
            "{} Removed instance at {}",
            "✓".green().bold(),
            path.display()
        );
    }

    Ok(())
}
