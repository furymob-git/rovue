use anyhow::Result;
use colored::Colorize;
use rovue_core::config::RovueConfig;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

/// The project name implied by an explicit `rovue init <dest>` argument.
///
/// `None` means the user did not name the project. The config is then written
/// without a `name:` key and every consumer falls back to the folder holding
/// `rovue.yaml`, which is the same rule git uses for a repository with no name.
fn derive_project_name(dest: Option<&str>) -> Option<String> {
    let dest = dest?.trim();
    if dest.is_empty() || dest == "." || dest == ".." {
        return None;
    }

    let file_name = Path::new(dest)
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")?;

    Some(file_name.to_string())
}

fn resolve_dir(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir)
        .or_else(|_| std::env::current_dir().map(|cwd| cwd.join(dir)))
        .unwrap_or_else(|_| dir.to_path_buf())
}

pub fn execute(
    dest: Option<String>,
    force: bool,
    template: Option<String>,
    json_mode: bool,
) -> Result<()> {
    // No destination means "init here": `rovue.yaml` lands in the current
    // directory instead of a new sub-folder.
    let target_dir = dest
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let project_name = derive_project_name(dest.as_deref());

    fs::create_dir_all(&target_dir)?;

    let config_path = target_dir.join("rovue.yaml");
    if config_path.exists() && !force {
        return Err(anyhow::anyhow!(
            "Project already initialized. Use --force to overwrite."
        ));
    }

    // `name` stays absent unless the user asked for one, so the fallback stays
    // the directory name.
    //
    // Every template writes an explicit `tree:`. The pre-1.0 behavior of
    // silently mirroring 13 services is gone: a new project says what it syncs.
    let template = template.as_deref().unwrap_or("service");
    let config = match template {
        // One service, mapped from `src/`. The smallest project that works.
        "service" | "minimal" => RovueConfig::minimal_project(project_name.as_deref()),
        // The whole place, service by service, written out so it can be trimmed.
        "place" => RovueConfig::place_project(project_name.as_deref()),
        other => {
            return Err(anyhow::anyhow!(
                "Unknown template '{other}'. Valid templates: service (one service mapped, the default), place (every place service, written out)."
            ));
        }
    };

    config.save_to_dir(&target_dir)?;

    let root_dir = target_dir.join(&config.root);
    fs::create_dir_all(&root_dir)?;

    let display_name = config.project_name(&resolve_dir(&target_dir));

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "name": display_name,
                "path": target_dir.display().to_string(),
                "template": template,
                "tree": config.effective_tree_rules(),
            })
        );
    } else {
        println!(
            "{} Initialized Rovue project {} at {}",
            "✓".green().bold(),
            display_name.bold(),
            target_dir.display()
        );
        for rule in config.effective_tree_rules() {
            println!(
                "  {}",
                format!("{} -> {}", rule.src.display(), rule.target).dimmed()
            );
        }
        println!(
            "{}",
            "Edit the tree: entries in rovue.yaml to change what syncs.".dimmed()
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_derive_project_name_ignores_empty_and_current_dir() {
        assert_eq!(derive_project_name(None), None);
        assert_eq!(derive_project_name(Some("")), None);
        assert_eq!(derive_project_name(Some("   ")), None);
        assert_eq!(derive_project_name(Some(".")), None);
        assert_eq!(derive_project_name(Some("./")), None);
        assert_eq!(derive_project_name(Some("..")), None);
    }

    #[test]
    fn test_derive_project_name_uses_last_path_segment() {
        assert_eq!(
            derive_project_name(Some("CustomProject")),
            Some("CustomProject".to_string())
        );
        assert_eq!(
            derive_project_name(Some("./custom-path/")),
            Some("custom-path".to_string())
        );
        assert_eq!(
            derive_project_name(Some("games/my-cool-game")),
            Some("my-cool-game".to_string())
        );
    }

    #[test]
    fn test_config_omits_name_when_not_requested() {
        let config = RovueConfig::default_project(None);
        let yaml = config.to_yaml_string().unwrap();
        assert!(
            !yaml.contains("name:"),
            "expected no `name:` key, got:\n{yaml}"
        );

        let named = RovueConfig::default_project(derive_project_name(Some("my-game")).as_deref());
        let yaml = named.to_yaml_string().unwrap();
        assert!(
            yaml.contains("name: my-game"),
            "expected `name: my-game`, got:\n{yaml}"
        );
    }

    #[test]
    fn test_project_name_falls_back_to_folder() {
        let temp = std::env::temp_dir().join("rovue-name-fallback");
        let _ = fs::create_dir_all(&temp);

        assert_eq!(
            RovueConfig::default_project(None).project_name(&temp),
            "rovue-name-fallback"
        );
        assert_eq!(
            RovueConfig::default_project(Some("explicit")).project_name(&temp),
            "explicit"
        );

        let _ = fs::remove_dir_all(&temp);
    }
}
