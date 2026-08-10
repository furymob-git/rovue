use anyhow::Result;
use colored::Colorize;
use rovue_core::builder::ProjectBuilder;
use rovue_core::config::RovueConfig;
use serde_json::json;
use std::path::{Path, PathBuf};

pub fn execute(
    output: Option<PathBuf>,
    path: PathBuf,
    target: Option<String>,
    use_xml: bool,
    minify: bool,
    json_mode: bool,
) -> Result<()> {
    let mut explicit_output_file: Option<PathBuf> = output;
    let mut explicit_target_kind: Option<String> = None;

    if let Some(ref t_str) = target {
        let lower = t_str.to_lowercase();
        if lower.ends_with(".rbxm") || lower.ends_with(".rbxmx") {
            explicit_target_kind = Some("model".to_string());
            if explicit_output_file.is_none() {
                explicit_output_file = Some(PathBuf::from(t_str));
            }
        } else if lower.ends_with(".rbxl") || lower.ends_with(".rbxlx") {
            explicit_target_kind = Some("place".to_string());
            if explicit_output_file.is_none() {
                explicit_output_file = Some(PathBuf::from(t_str));
            }
        } else if lower == "model" || lower == "place" {
            explicit_target_kind = Some(lower);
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
    } else if let Some(ref out) = explicit_output_file {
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
        || explicit_output_file
            .as_ref()
            .and_then(|p| p.extension())
            .map_or(false, |e| {
                e.eq_ignore_ascii_case("rbxlx") || e.eq_ignore_ascii_case("rbxmx")
            });

    let ext = if format_xml {
        if is_place { "rbxlx" } else { "rbxmx" }
    } else {
        if is_place { "rbxl" } else { "rbxm" }
    };

    let output_file = explicit_output_file
        .unwrap_or_else(|| PathBuf::from(format!("{}.{}", default_name, ext)));

    ProjectBuilder::build(&path, &output_file, is_place, format_xml)?;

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
