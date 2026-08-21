use anyhow::Result;
use colored::Colorize;
use rovue_core::config::RovueConfig;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

fn derive_project_name(name_override: Option<&str>, target_dir: &Path) -> String {
    let trimmed_override = name_override
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".");

    if let Some(name) = trimmed_override {
        let path_candidate = Path::new(name);
        if let Some(file_name) = path_candidate
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && *s != ".")
        {
            return file_name.to_string();
        }
        return name.to_string();
    }

    let absolute_path = std::fs::canonicalize(target_dir)
        .or_else(|_| {
            if target_dir.is_absolute() {
                Ok(target_dir.to_path_buf())
            } else {
                std::env::current_dir().map(|cwd| cwd.join(target_dir))
            }
        })
        .unwrap_or_else(|_| target_dir.to_path_buf());

    absolute_path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && *s != ".")
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Project".to_string())
}

pub fn execute(
    path: Option<PathBuf>,
    name: Option<String>,
    force: bool,
    _no_git: bool,
    template: Option<String>,
    json_mode: bool,
) -> Result<()> {
    let target_dir = path.unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&target_dir)?;

    let proj_name = derive_project_name(name.as_deref(), &target_dir);

    let config_path = target_dir.join("rovue.yaml");
    if config_path.exists() && !force {
        if json_mode {
            println!(
                "{}",
                json!({ "status": "error", "message": "Project already initialized. Use --force to overwrite." })
            );
        } else {
            eprintln!(
                "{} Project already initialized. Use --force to overwrite.",
                "Error:".red().bold()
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

    let root_dir = target_dir.join(&config.root);
    fs::create_dir_all(&root_dir)?;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_derive_project_name_from_dot_and_paths() {
        let temp = std::env::temp_dir().join(format!("rovue-test-{}", std::process::id()));
        let game_dir = temp.join("my-cool-game");
        let _ = fs::create_dir_all(&game_dir);

        // 1. None override with game_dir
        assert_eq!(derive_project_name(None, &game_dir), "my-cool-game");

        // 2. "." override with game_dir should still use folder name
        assert_eq!(derive_project_name(Some("."), &game_dir), "my-cool-game");

        // 3. Path override (e.g. "./custom-path/") extracts last folder name
        assert_eq!(
            derive_project_name(Some("./custom-path/"), &game_dir),
            "custom-path"
        );

        // 4. Explicit project name
        assert_eq!(
            derive_project_name(Some("CustomProject"), &game_dir),
            "CustomProject"
        );

        let _ = fs::remove_dir_all(&temp);
    }
}
