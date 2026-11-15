use anyhow::Result;
use colored::Colorize;
use rovue_core::cleanup::{strip_defaults, strip_defaults_in_project, CleanupReport};
use rovue_core::config::RovueConfig;
use rovue_core::diagnostics::resolve_project_dir;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Remove properties whose value is exactly the engine's captured default.
///
/// An explicit path is cleaned recursively; with no path the project found
/// above the current directory decides the source roots, so `.git`, generated
/// output and unrelated folders are never walked.
pub fn execute(path: Option<PathBuf>, check: bool, json_mode: bool) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let report = match path {
        Some(path) => {
            let target = if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            };
            strip_defaults(&target, check)?
        }
        None => match resolve_project_dir(None) {
            Ok(project_dir) => {
                let config = RovueConfig::load_from_dir(&project_dir)
                    .unwrap_or_else(|_| RovueConfig::default_project(None));
                strip_defaults_in_project(&project_dir, &config, check)?
            }
            // Not a project: an explicit `rovue clean` still means "clean what
            // is here", never "do nothing because no rovue.yaml exists".
            Err(_) => strip_defaults(&cwd, check)?,
        },
    };

    let failed = check && !report.is_clean();

    if json_mode {
        println!("{}", report_json(&report, check));
    } else {
        print_human(&report, check);
    }

    if failed {
        std::process::exit(1);
    }

    Ok(())
}

/// The startup pass for `serve`, `push` and `pull`.
///
/// Returns the JSON summary to embed in a command's `--json` response, or
/// `None` when cleanup is disabled. A failure is reported as a warning instead
/// of aborting: syncing is the operation the user asked for, and a read-only
/// file must not turn a push into a failure.
pub fn run_sync_cleanup(
    project_dir: &Path,
    config: &RovueConfig,
    enabled: bool,
    json_mode: bool,
) -> Option<Value> {
    let enabled = enabled && config.defaults.strip && config.defaults.on_sync;
    if !enabled {
        return None;
    }

    let report = match strip_defaults_in_project(project_dir, config, false) {
        Ok(report) => report,
        Err(error) => {
            if !json_mode {
                eprintln!(
                    "{}",
                    format!("default-value cleanup skipped: {error}").yellow()
                );
            }
            return None;
        }
    };

    if !json_mode {
        print_sync_summary(&report);
    }

    Some(report_json(&report, false))
}

fn print_sync_summary(report: &CleanupReport) {
    if !report.capture_available {
        println!(
            "{}",
            "▲ No captured engine defaults yet; skipped default-value cleanup. Connect Studio once to create a capture."
                .yellow()
        );
        return;
    }

    if !report.is_clean() {
        println!(
            "{} Removed {} default-valued propert{} from {} meta.yaml file(s)",
            "✓".green().bold(),
            report.removed_count(),
            if report.removed_count() == 1 {
                "y"
            } else {
                "ies"
            },
            report.changed_files.len()
        );
    }

    for warning in &report.warnings {
        eprintln!("{} {warning}", "▲".yellow().bold());
    }
}

fn print_human(report: &CleanupReport, check: bool) {
    if !report.capture_available {
        println!(
            "{}",
            "▲ No captured engine defaults are available, so nothing could be compared. Connect Studio once (or import a capture with `rovue defaults --import <file>`)."
                .yellow()
        );
        return;
    }

    if check {
        if report.is_clean() {
            println!(
                "{} No default-valued properties found in {} meta.yaml file(s).",
                "✓".green().bold(),
                report.scanned_files
            );
        } else {
            println!(
                "{} {} default-valued propert{} in {} meta.yaml file(s) (run `rovue clean` to remove them):",
                "✖".red().bold(),
                report.removed_count(),
                if report.removed_count() == 1 { "y" } else { "ies" },
                report.changed_files.len()
            );
            for removed in &report.removed {
                println!(
                    "  {} {}.{}",
                    display_path(&removed.file).dimmed(),
                    removed.class_name,
                    removed.property
                );
            }
        }
    } else if report.is_clean() {
        println!(
            "{} No default-valued properties found in {} meta.yaml file(s).",
            "✓".green().bold(),
            report.scanned_files
        );
    } else {
        println!(
            "{} Removed {} default-valued propert{} from {} meta.yaml file(s).",
            "✓".green().bold(),
            report.removed_count(),
            if report.removed_count() == 1 {
                "y"
            } else {
                "ies"
            },
            report.changed_files.len()
        );
    }

    for warning in &report.warnings {
        eprintln!("{} {warning}", "▲".yellow().bold());
    }
}

fn report_json(report: &CleanupReport, check: bool) -> Value {
    let removed: Vec<Value> = report
        .removed
        .iter()
        .map(|removed| {
            json!({
                "file": display_path(&removed.file),
                "class": removed.class_name,
                "property": removed.property,
            })
        })
        .collect();

    json!({
        "status": if check && !report.is_clean() { "check_failed" } else { "success" },
        "captureAvailable": report.capture_available,
        "scannedFiles": report.scanned_files,
        "changedFiles": report.changed_files.iter().map(|path| display_path(path)).collect::<Vec<_>>(),
        "removedProperties": report.removed_count(),
        "removed": removed,
        "warnings": report.warnings,
    })
}

fn display_path(path: &Path) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    path.strip_prefix(&cwd)
        .unwrap_or(path)
        .display()
        .to_string()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}
