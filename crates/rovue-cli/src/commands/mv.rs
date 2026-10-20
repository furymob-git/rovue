use anyhow::Result;
use colored::Colorize;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(src: PathBuf, dst: PathBuf, force: bool, json_mode: bool) -> Result<()> {
    if !src.exists() {
        return Err(anyhow::anyhow!("Source path does not exist"));
    }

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
