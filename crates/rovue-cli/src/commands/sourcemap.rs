use anyhow::Result;
use colored::Colorize;
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use rovue_core::config::RovueConfig;
use rovue_core::sourcemap::{SourcemapGenerator, SourcemapNode};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub fn execute(
    output: PathBuf,
    path: Option<PathBuf>,
    project: Option<PathBuf>,
    watch: bool,
    pretty: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let (config, project_dir) = resolve_project(&current_dir, project.as_deref(), path.as_deref())?;

    let root_override = path.map(|path| {
        if path.is_absolute() {
            path
        } else {
            project_dir.join(path)
        }
    });

    write_once(
        &config,
        &project_dir,
        root_override.as_deref(),
        &output,
        pretty,
        json_mode,
    )?;

    if watch {
        if !json_mode {
            println!(
                "{} Watching {} for changes…",
                "⟳".cyan().bold(),
                project_dir.display().to_string().dimmed()
            );
        }

        let watch_paths = watch_paths(&config, &project_dir);
        let (tx, rx) = mpsc::channel();

        let mut watcher = RecommendedWatcher::new(tx, Config::default())?;
        for watch_path in &watch_paths {
            watcher.watch(watch_path, RecursiveMode::Recursive)?;
        }

        let debounce = Duration::from_millis(200);
        let mut last_regen = Instant::now();

        loop {
            match rx.recv() {
                Ok(Ok(event)) => {
                    if is_own_output(&event, &output, &current_dir) {
                        continue;
                    }

                    // Drain any queued events within the debounce window.
                    while rx.try_recv().is_ok() {}

                    if last_regen.elapsed() < debounce {
                        continue;
                    }
                    last_regen = Instant::now();

                    if let Err(error) = write_once(
                        &config,
                        &project_dir,
                        root_override.as_deref(),
                        &output,
                        pretty,
                        json_mode,
                    ) {
                        if !json_mode {
                            eprintln!(
                                "{} Sourcemap regeneration failed: {}",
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

/// Write `sourcemap.json` once, without watching.
///
/// Shared with `rovue serve`: generation and printing are separate so the
/// server can refresh the file silently.
pub fn write_once(
    config: &RovueConfig,
    project_dir: &Path,
    root_override: Option<&Path>,
    output: &Path,
    pretty: bool,
    json_mode: bool,
) -> Result<SourcemapNode> {
    let map_tree = refresh(config, project_dir, root_override, output, pretty)?;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "output": output.display().to_string(),
                "pretty": pretty,
                "root": {
                    "name": map_tree.name,
                    "className": map_tree.class_name,
                    "children": map_tree.children.len(),
                }
            })
        );
    } else {
        println!(
            "{} Generated sourcemap at {} {}",
            "✓".green().bold(),
            output.display().to_string().bold(),
            if pretty { "[Pretty]" } else { "[Minified]" }.dimmed()
        );
    }

    Ok(map_tree)
}

/// Generate and write the sourcemap without printing anything.
pub fn refresh(
    config: &RovueConfig,
    project_dir: &Path,
    root_override: Option<&Path>,
    output: &Path,
    pretty: bool,
) -> Result<SourcemapNode> {
    let map_tree = match root_override {
        Some(root) => SourcemapGenerator::generate_for_dir(root, project_dir)?,
        None => SourcemapGenerator::generate(config, project_dir)?,
    };
    SourcemapGenerator::write_to_file(&map_tree, output, pretty)?;
    Ok(map_tree)
}

fn resolve_project(
    current_dir: &Path,
    project: Option<&Path>,
    path: Option<&Path>,
) -> Result<(RovueConfig, PathBuf)> {
    // An explicit `--project` is the caller's word: honour it or fail loudly.
    if let Some(project) = project {
        let candidate = resolve_path(current_dir, project);
        let dir = rovue_core::diagnostics::resolve_project_dir(Some(candidate.clone()))
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        let config =
            RovueConfig::load_from_dir(&dir).map_err(|error| anyhow::anyhow!(error.to_string()))?;
        return Ok((config, dir));
    }

    // A `--path` naming a project directory wins over the working directory:
    // `rovue sourcemap --path plugin` must read `plugin/rovue.yaml`.
    if let Some(path) = path {
        let candidate = resolve_path(current_dir, path);
        for dir in candidate.ancestors() {
            if let Ok(config) = RovueConfig::load_from_dir(dir) {
                return Ok((config, dir.to_path_buf()));
            }
        }
    }

    if let Ok(dir) = rovue_core::diagnostics::resolve_project_dir(None) {
        if let Ok(config) = RovueConfig::load_from_dir(&dir) {
            return Ok((config, dir));
        }
    }

    Ok((
        RovueConfig::default_project(None),
        current_dir.to_path_buf(),
    ))
}

fn resolve_path(current_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        current_dir.join(path)
    }
}

/// Every directory that can change the sourcemap. Watching the project root
/// instead would also watch the output file and regenerate forever.
pub(crate) fn watch_paths(config: &RovueConfig, project_dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = config
        .effective_tree_rules()
        .iter()
        .map(|rule| project_dir.join(&rule.src))
        .filter(|path| path.is_dir())
        .collect();

    if paths.is_empty() {
        let root = project_dir.join(&config.root);
        paths.push(if root.is_dir() {
            root
        } else {
            project_dir.to_path_buf()
        });
    }

    paths.sort();
    paths.dedup();
    paths
}

fn is_own_output(event: &Event, output: &Path, current_dir: &Path) -> bool {
    let output = resolve_path(current_dir, output);
    let output = std::fs::canonicalize(&output).unwrap_or(output);
    event.paths.iter().all(|path| {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        path == output
    })
}
