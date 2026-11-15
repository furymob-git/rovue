use anyhow::Result;
use colored::Colorize;
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use rovue_core::config::RovueConfig;
use rovue_core::export_rojo::{RojoExport, RojoProjectExporter};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Write a Rojo project file that mirrors this Rovue project.
///
/// The file is a projection, not a second source of truth: it is regenerated
/// from `rovue.yaml` and belongs in `.gitignore`. Tools that only understand
/// Rojo (roblox-ts, `wally publish` and editors) read it without knowing Rovue
/// exists.
pub fn execute_rojo(
    output: Option<PathBuf>,
    project: Option<PathBuf>,
    watch: bool,
    pretty: bool,
    check: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let project_dir = rovue_core::diagnostics::resolve_project_dir(project)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let config = RovueConfig::load_from_dir(&project_dir)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;

    let output = match output {
        Some(path) if path.is_absolute() => path,
        Some(path) => current_dir.join(path),
        None => project_dir.join("default.project.json"),
    };

    if check {
        return check_once(&config, &project_dir, &output, pretty, json_mode);
    }

    write_once(&config, &project_dir, &output, pretty, json_mode)?;

    if watch {
        if !json_mode {
            println!(
                "{} Watching {} for changes…",
                "⟳".cyan().bold(),
                project_dir.display().to_string().dimmed()
            );
        }

        let (tx, rx) = mpsc::channel();
        let mut watcher = RecommendedWatcher::new(tx, Config::default())?;
        watcher.watch(&project_dir, RecursiveMode::Recursive)?;

        let debounce = Duration::from_millis(200);
        let mut last_regen = Instant::now();

        loop {
            match rx.recv() {
                Ok(Ok(event)) => {
                    if is_own_output(&event, &output) {
                        continue;
                    }
                    while rx.try_recv().is_ok() {}

                    if last_regen.elapsed() < debounce {
                        continue;
                    }
                    last_regen = Instant::now();

                    if let Err(error) =
                        write_once(&config, &project_dir, &output, pretty, json_mode)
                    {
                        if !json_mode {
                            eprintln!(
                                "{} Rojo project regeneration failed: {}",
                                "✗".red().bold(),
                                error
                            );
                        }
                    }
                }
                Ok(Err(error)) => {
                    if !json_mode {
                        eprintln!("{} Watch error: {}", "✗".red().bold(), error);
                    }
                }
                Err(error) => {
                    if !json_mode {
                        eprintln!("{} Watch error: {}", "✗".red().bold(), error);
                    }
                    break;
                }
            }
        }
    }

    Ok(())
}

fn write_once(
    config: &RovueConfig,
    project_dir: &Path,
    output: &Path,
    pretty: bool,
    json_mode: bool,
) -> Result<RojoExport> {
    let export = RojoProjectExporter::export(config, project_dir)?;
    let content = RojoProjectExporter::to_json_string(&export, pretty)?;

    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(output, content)?;

    for warning in &export.warnings {
        if !json_mode {
            eprintln!("{} {}", "!".yellow().bold(), warning);
        }
    }

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "format": "rojo",
                "output": output.display().to_string(),
                "warnings": export.warnings,
            })
        );
    } else {
        println!(
            "{} Generated Rojo project at {} {}",
            "✓".green().bold(),
            output.display().to_string().bold(),
            if pretty { "[Pretty]" } else { "[Minified]" }.dimmed()
        );
    }

    Ok(export)
}

/// Fail when the projection on disk no longer matches the project.
///
/// This is the CI guard for the generated file: a hand-edited or stale
/// `default.project.json` silently changes what roblox-ts and Wally see.
fn check_once(
    config: &RovueConfig,
    project_dir: &Path,
    output: &Path,
    pretty: bool,
    json_mode: bool,
) -> Result<()> {
    let export = RojoProjectExporter::export(config, project_dir)?;
    let expected = RojoProjectExporter::to_json_string(&export, pretty)?;

    let actual = match std::fs::read_to_string(output) {
        Ok(actual) => actual,
        Err(_) => {
            anyhow::bail!("{} is missing; run `rovue export rojo`", output.display());
        }
    };

    if actual != expected {
        anyhow::bail!(
            "{} is out of date; run `rovue export rojo`",
            output.display()
        );
    }

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "up-to-date",
                "format": "rojo",
                "output": output.display().to_string(),
            })
        );
    } else {
        println!(
            "{} {} is up to date",
            "✓".green().bold(),
            output.display().to_string().bold()
        );
    }

    Ok(())
}

fn is_own_output(event: &Event, output: &Path) -> bool {
    let output = std::fs::canonicalize(output).unwrap_or_else(|_| output.to_path_buf());
    event.paths.iter().all(|path| {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        path == output
    })
}
