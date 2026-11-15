use anyhow::{bail, Context, Result};
use colored::Colorize;
use rovue_core::config::RovueConfig;
use rovue_core::syncback::{syncback, SyncbackOptions};
use std::path::{Path, PathBuf};

/// Write a place file back into the project's `tree:` layout.
///
/// The inverse of `rovue serve`: useful when the authoritative copy of a place
/// only exists as a `.rbxl` (Studio, another machine, a downloaded release).
pub fn execute(
    file: Option<PathBuf>,
    project: Option<PathBuf>,
    force: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let project_dir = rovue_core::diagnostics::resolve_project_dir(project)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let config = RovueConfig::load_from_dir(&project_dir)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;

    let source = match file {
        Some(file) => resolve_path(&current_dir, &file),
        None => find_place_file(&project_dir, &config).context(
            "no place file: pass the .rbxl/.rbxlx path, or build one with `rovue build`",
        )?,
    };
    ensure_place_extension(&source)?;

    if !json_mode {
        println!(
            "{} Reading {} into {}…",
            "↓".cyan().bold(),
            source.display().to_string().dimmed(),
            project_dir.display().to_string().dimmed()
        );
    }

    let report = syncback(&SyncbackOptions {
        source,
        project_dir: project_dir.clone(),
        force,
    })
    .map_err(|error| anyhow::anyhow!(error.to_string()))?;

    // A skipped rule means the place does not contain what the project expects.
    // That is never fatal (the place may simply be older), but it must be
    // visible, because the files for that subtree were left untouched.
    let skipped: Vec<String> = report
        .rules
        .iter()
        .filter_map(|rule| rule.skipped.clone())
        .collect();

    if json_mode {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        for rule in &report.rules {
            match &rule.skipped {
                Some(reason) => println!(
                    "{} {} {}",
                    "·".dimmed(),
                    rule.target.dimmed(),
                    reason.dimmed()
                ),
                None => println!(
                    "{} {} {}",
                    "✓".green().bold(),
                    rule.target.bold(),
                    format!(
                        "→ {} ({} instances, {} scripts)",
                        rule.path, rule.instances, rule.scripts
                    )
                    .dimmed()
                ),
            }
        }

        for warning in &report.warnings {
            eprintln!(
                "{} {}: {}",
                "!".yellow().bold(),
                warning.path.display(),
                warning.reason
            );
        }

        println!(
            "{} Wrote {} instances and {} scripts into {}",
            "✓".green().bold(),
            report.instances.to_string().bold(),
            report.scripts.to_string().bold(),
            project_dir.display().to_string().dimmed()
        );
        if !skipped.is_empty() {
            println!(
                "{} {} tree rule(s) had nothing in the place and were left alone",
                "→".cyan().bold(),
                skipped.len()
            );
        }
    }

    Ok(())
}

/// The place a project would have built, if any.
fn find_place_file(project_dir: &Path, config: &RovueConfig) -> Option<PathBuf> {
    let name = config.project_name(project_dir);
    [
        project_dir.join("build").join(format!("{name}.rbxl")),
        project_dir.join(format!("{name}.rbxl")),
        project_dir.join("build").join(format!("{name}.rbxlx")),
        project_dir.join(format!("{name}.rbxlx")),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

fn resolve_path(current_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        current_dir.join(path)
    }
}

/// `rovue syncback` is destructive; keep the failure message actionable.
pub fn ensure_place_extension(path: &Path) -> Result<()> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extension != "rbxl" && extension != "rbxlx" {
        bail!(
            "'{}' is not a place file; pass a .rbxl or .rbxlx",
            path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_report_serializes_the_camel_case_contract() {
        let report = rovue_core::syncback::SyncbackReport {
            status: "success".to_string(),
            source: PathBuf::from("place.rbxl"),
            project: PathBuf::from("."),
            force: true,
            rules: vec![rovue_core::syncback::SyncbackRuleReport {
                target: "game.ReplicatedStorage".to_string(),
                path: "src".to_string(),
                instances: 3,
                scripts: 1,
                skipped: None,
            }],
            instances: 3,
            scripts: 1,
            warnings: Vec::new(),
        };

        let json = serde_json::to_value(&report).expect("report serializes");
        assert_eq!(json["rules"][0]["path"], "src");
        assert_eq!(json["rules"][0]["skipped"], serde_json::Value::Null);
        assert_eq!(json["instances"], 3);
    }

    #[test]
    fn the_place_extension_check_names_the_expected_files() {
        assert!(ensure_place_extension(Path::new("game.rbxl")).is_ok());
        assert!(ensure_place_extension(Path::new("game.RBXLX")).is_ok());
        let error = ensure_place_extension(Path::new("game.rbxm")).unwrap_err();
        assert!(error.to_string().contains(".rbxl"));
    }
}
