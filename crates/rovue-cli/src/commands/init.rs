use anyhow::Result;
use colored::Colorize;
use rovue_core::config::RovueConfig;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

pub fn execute(
    path: Option<PathBuf>,
    name: Option<String>,
    force: bool,
    no_git: bool,
    template: Option<String>,
    json_mode: bool,
) -> Result<()> {
    let target_dir = path.unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&target_dir)?;

    let proj_name = name.unwrap_or_else(|| {
        target_dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "MyRovueGame".to_string())
    });

    let config_path = target_dir.join("rovue.yaml");
    if config_path.exists() && !force {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "Project already initialized. Use --force to overwrite." })
            );
        } else {
            eprintln!(
                "{} {}",
                "Error:".red().bold(),
                "Project already initialized. Use --force to overwrite."
            );
        }
        return Ok(());
    }

    let is_minimal = template.as_deref() == Some("minimal");
    let config = if is_minimal {
        RovueConfig::minimal_project(&proj_name)
    } else {
        RovueConfig::default_project(&proj_name)
    };

    config.save_to_dir(&target_dir)?;

    for rule in config.effective_sync_rules() {
        fs::create_dir_all(target_dir.join(&rule.src))?;
    }

    if !no_git {
        let gitignore = target_dir.join(".gitignore");
        if !gitignore.exists() {
            fs::write(gitignore, "/target\nsourcemap.json\n*.tmp\n")?;
        }
    }

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "name": proj_name,
                "path": target_dir.display().to_string()
            })
        );
    } else {
        println!(
            "{} Initialized Rovue project {} at {}",
            "✓".green().bold(),
            proj_name.bold(),
            target_dir.display()
        );
    }

    Ok(())
}
