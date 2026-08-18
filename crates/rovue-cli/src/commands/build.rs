use anyhow::{bail, Result};
use colored::Colorize;
use rovue_core::builder::ProjectBuilder;
use rovue_core::config::RovueConfig;
use serde_json::json;
use std::path::{Path, PathBuf};

fn model_root_name(config: Option<&RovueConfig>, source_dir: &Path) -> Option<String> {
    let config = config?;

    let rules = config.effective_sync_rules();
    if rules.len() == 1 {
        let rule = &rules[0];
        if let Some(name) = rule
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            return Some(name.to_string());
        }

        if let Some(name) = rule
            .target
            .trim()
            .rsplit(['.', '/'])
            .find(|part| !part.is_empty() && !part.eq_ignore_ascii_case("game"))
        {
            return Some(name.to_string());
        }
    }

    if rules.len() > 1 {
        let name = config.name.trim();
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }

    // A single root rule targeting `game` has no useful target leaf. In that
    // case the project name is the least surprising fallback.
    if rules.len() == 1 && !config.name.trim().is_empty() {
        return Some(config.name.trim().to_string());
    }

    source_dir
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
}

pub fn execute(
    output: Option<PathBuf>,
    path: PathBuf,
    target: Option<String>,
    use_xml: bool,
    minify: bool,
    json_mode: bool,
) -> Result<()> {
    let mut explicit_target_kind: Option<String> = None;

    if let Some(ref t_str) = target {
        let lower = t_str.to_lowercase();
        if lower == "model" || lower == "place" {
            explicit_target_kind = Some(lower);
        } else if lower.ends_with(".rbxm") || lower.ends_with(".rbxmx") {
            explicit_target_kind = Some("model".to_string());
        } else if lower.ends_with(".rbxl") || lower.ends_with(".rbxlx") {
            explicit_target_kind = Some("place".to_string());
        } else {
            bail!(
                "Invalid target '{}'. Valid targets are 'place' or 'model'",
                t_str
            );
        }
    }

    let config_opt = RovueConfig::load_from_dir(Path::new("."))
        .or_else(|_| RovueConfig::load_from_dir(&path))
        .ok();

    let mut inferred_kind: Option<&str> = None;
    let mut project_name: Option<String> = None;

    if let Some(ref cfg) = config_opt {
        if !cfg.name.is_empty() && cfg.name != "RovueProject" {
            project_name = Some(cfg.name.clone());
        }
        for rule in cfg.effective_sync_rules() {
            let t = rule.target.trim();
            if t.starts_with("game.Workspace")
                || t.starts_with("game.ReplicatedStorage")
                || t.starts_with("Workspace.")
                || t.starts_with("ReplicatedStorage.")
            {
                inferred_kind = Some("model");
                if project_name.is_none() {
                    let parts: Vec<&str> = t.split('.').collect();
                    if let Some(&last_part) = parts.last() {
                        if !last_part.is_empty() {
                            project_name = Some(last_part.to_string());
                        }
                    }
                }
                break;
            }
        }
    }

    let is_place = if let Some(ref k) = explicit_target_kind {
        k != "model"
    } else if let Some(ref out) = output {
        let ext = out.extension().and_then(|s| s.to_str()).unwrap_or("");
        !ext.eq_ignore_ascii_case("rbxm") && !ext.eq_ignore_ascii_case("rbxmx")
    } else if let Some(k) = inferred_kind {
        k != "model"
    } else {
        true
    };

    let default_name = project_name.unwrap_or_else(|| {
        if is_place {
            "place".to_string()
        } else {
            "model".to_string()
        }
    });

    let format_xml = use_xml
        || output
            .as_ref()
            .and_then(|p| p.extension())
            .is_some_and(|e| e.eq_ignore_ascii_case("rbxlx") || e.eq_ignore_ascii_case("rbxmx"));

    let ext = if format_xml {
        if is_place {
            "rbxlx"
        } else {
            "rbxmx"
        }
    } else {
        if is_place {
            "rbxl"
        } else {
            "rbxm"
        }
    };

    let output_file = output.unwrap_or_else(|| PathBuf::from(format!("{}.{}", default_name, ext)));
    let root_name = if is_place {
        None
    } else {
        model_root_name(config_opt.as_ref(), &path)
    };

    ProjectBuilder::build_with_root_name(
        &path,
        &output_file,
        is_place,
        format_xml,
        root_name.as_deref(),
    )?;

    let format_str = if format_xml { "XML" } else { "Binary" };

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "output": output_file.display().to_string(),
                "target": if is_place { "place" } else { "model" },
                "format": format_str,
                "minified": minify
            })
        );
    } else {
        println!(
            "{} Successfully built {} ({} {}) from {}",
            "✓".green().bold(),
            output_file.display().to_string().bold(),
            if is_place { "Place" } else { "Model" },
            format!("[{}]", format_str).dimmed(),
            path.display()
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rovue_core::config::SyncRule;
    use std::path::PathBuf;

    #[test]
    fn model_root_uses_single_sync_display_name() {
        let mut config = RovueConfig::default_project("Project");
        config.sync = Some(vec![SyncRule {
            name: Some("Nodeal".to_string()),
            src: PathBuf::from("src"),
            target: "game.Workspace.Nodeal".to_string(),
        }]);

        assert_eq!(
            model_root_name(Some(&config), Path::new("src")),
            Some("Nodeal".to_string())
        );
    }

    #[test]
    fn model_root_uses_project_name_for_multiple_syncs() {
        let mut config = RovueConfig::default_project("Nodeal");
        config.sync = Some(vec![
            SyncRule {
                name: Some("Shared".to_string()),
                src: PathBuf::from("src/Shared"),
                target: "game.ReplicatedStorage.Shared".to_string(),
            },
            SyncRule {
                name: Some("Server".to_string()),
                src: PathBuf::from("src/Server"),
                target: "game.ServerScriptService".to_string(),
            },
        ]);

        assert_eq!(
            model_root_name(Some(&config), Path::new("src")),
            Some("Nodeal".to_string())
        );
    }

    #[test]
    fn model_root_derives_single_sync_target_when_display_name_is_missing() {
        let mut config = RovueConfig::default_project("Project");
        config.sync = Some(vec![SyncRule {
            name: None,
            src: PathBuf::from("src"),
            target: "game.Workspace.Nodeal".to_string(),
        }]);

        assert_eq!(
            model_root_name(Some(&config), Path::new("src")),
            Some("Nodeal".to_string())
        );
    }
}
