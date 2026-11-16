use anyhow::Result;
use colored::Colorize;
use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};
use rovue_core::config::{load_workspace, RovueConfig, SyncMode, WorkspaceProject};
use rovue_core::server::RovueServer;
use serde_json::json;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[allow(clippy::too_many_arguments)]
pub async fn execute(
    port: u16,
    address: String,
    project: Option<PathBuf>,
    watch_dir: Option<PathBuf>,
    mode_override: Option<SyncMode>,
    no_sourcemap: bool,
    no_reconcile: bool,
    no_strip_defaults: bool,
    verbose: bool,
    json_mode: bool,
    single: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let project_arg = project.is_some();
    let mut project_dir = project
        .as_ref()
        .map(|project| current_dir.join(project))
        .unwrap_or_else(|| current_dir.clone());

    // Several projects below one directory are served together: one watcher,
    // one Studio connection, one merged rule set. An explicit `--watch-dir` or
    // `--single` keeps the one-project behavior. A directory that only holds
    // one project below it serves that project rather than the default one.
    let workspace = if single || watch_dir.is_some() {
        None
    } else {
        Some(load_workspace(&project_dir)?)
    };
    let merged_workspace = workspace.as_ref().filter(|workspace| workspace.is_merged());
    let lone_project: Option<&WorkspaceProject> = match &workspace {
        Some(workspace) if !workspace.is_merged() && workspace.primary_dir.is_none() => {
            workspace.projects.first()
        }
        _ => None,
    };
    if let Some(lone) = lone_project {
        project_dir = lone.dir.clone();
    }

    let (mut config, config_found, watch_dir, workspace_root) = if let Some(workspace) =
        merged_workspace
    {
        (
            workspace.config.clone(),
            true,
            workspace.root.clone(),
            Some(workspace.root.clone()),
        )
    } else {
        let loaded = match lone_project.map(|lone| lone.config.clone()) {
            Some(config) => Some(config),
            None => match RovueConfig::load_from_dir(&project_dir) {
                Ok(config) => Some(config),
                Err(_) if project_arg => {
                    anyhow::bail!(
                        "no rovue.yaml or rovue.json found in {}",
                        project_dir.display()
                    );
                }
                Err(_) => None,
            },
        };
        match loaded {
            Some(config) => {
                let watch_dir = watch_dir.unwrap_or_else(|| project_dir.join(&config.root));
                // A lone descendant project reloads from its own directory,
                // not from the parent that holds no `rovue.yaml`.
                let root = lone_project.map(|lone| lone.dir.clone());
                (config, true, watch_dir, root)
            }
            None => {
                if !json_mode {
                    eprintln!(
                        "{}",
                        format!(
                            "[serve] warning: no rovue.yaml or rovue.json found in {}",
                            project_dir.display()
                        )
                        .yellow()
                        .bold()
                    );
                    eprintln!(
                        "{}",
                        "[serve] serving the DEFAULT project: `src/` is mapped onto the matching DataModel services."
                            .yellow()
                    );
                    eprintln!(
                        "{}",
                        "[serve] create one with `rovue init`, or point at an existing one with `--project <dir>`."
                            .yellow()
                    );
                }
                let config = RovueConfig::default_project(None);
                let watch_dir = watch_dir.unwrap_or_else(|| project_dir.join(&config.root));
                (config, false, watch_dir, None)
            }
        }
    };

    if let Some(mode) = mode_override {
        config.mode = mode;
    }

    let active_mode = config.mode;

    // Files written before the watcher starts cannot echo back into a push, and
    // a project that has accumulated defaults gets its first sync already clean.
    let cleanup_root = workspace_root.as_deref().unwrap_or(&project_dir);
    let defaults_cleanup =
        super::clean::run_sync_cleanup(cleanup_root, &config, !no_strip_defaults, json_mode);

    // luau-lsp reads `sourcemap.json` from the workspace root; keeping it fresh
    // is what makes `game.*` resolve without a manual `rovue sourcemap`.
    if !no_sourcemap {
        let targets = sourcemap_targets(merged_workspace, &project_dir, &config);
        start_sourcemap_writer(targets, json_mode);
    }

    if json_mode {
        let projects: Vec<String> = merged_workspace
            .map(|workspace| {
                workspace
                    .summaries()
                    .into_iter()
                    .map(|(dir, _)| if dir.is_empty() { ".".to_string() } else { dir })
                    .collect()
            })
            .unwrap_or_default();
        println!(
            "{}",
            json!({
                "status": "serving",
                "address": address,
                "port": port,
                "syncMode": active_mode.to_string(),
                "watchDir": watch_dir.display().to_string(),
                "configFound": config_found,
                "projects": projects,
                "defaultsCleanup": defaults_cleanup
            })
        );
    } else {
        println!(
            "{} Starting Rovue WebSocket server on {}:{} [mode: {}] watching {}",
            "[serve]".cyan().bold(),
            address.bold(),
            port,
            active_mode.to_string().yellow().bold(),
            watch_dir.display()
        );
        if let Some(workspace) = merged_workspace {
            println!(
                "{} Workspace: {} projects merged",
                "[serve]".cyan().bold(),
                workspace.projects.len().to_string().bold()
            );
            for (dir, project_config) in workspace.summaries() {
                let label = if dir.is_empty() { ".".to_string() } else { dir };
                let rules = project_config.effective_tree_rules();
                if rules.is_empty() {
                    println!("{}   {} (no rules)", "[serve]".cyan(), label.bold());
                    continue;
                }
                for rule in rules {
                    println!(
                        "{}   {}: {} -> {}",
                        "[serve]".cyan(),
                        label.bold(),
                        rule.src.display(),
                        rule.target
                    );
                }
            }
        }
    }

    let mut server = RovueServer::new(
        config,
        &address,
        port,
        &watch_dir,
        mode_override,
        !no_sourcemap,
        verbose,
        !no_reconcile,
    );
    // A forced `push`/`pull`/`sync` starts this server for one transfer and
    // sends that transfer immediately. The environment marker is set only on
    // that child process; a person running `serve --no-reconcile` is not
    // headless and still gets the project's mode/priority on connect.
    if std::env::var_os("ROVUE_EPHEMERAL_SERVER").is_some() {
        server = server.with_headless(true);
    }
    if let Some(root) = workspace_root {
        server = server.with_workspace_root(root);
    }
    if let Some(workspace) = merged_workspace {
        // Only these directories are project content. Everything else below
        // the workspace root (`.git`, docs, generated files) is out of scope.
        let sources: Vec<PathBuf> = workspace
            .config
            .effective_tree_rules()
            .iter()
            .map(|rule| workspace.root.join(&rule.src))
            .collect();
        let config_dirs: Vec<PathBuf> = workspace
            .projects
            .iter()
            .map(|project| project.dir.clone())
            .collect();
        server = server
            .with_sync_sources(sources)
            .with_config_dirs(config_dirs);
    } else if let Some(lone) = lone_project {
        // Watch the lone project's own `rovue.yaml` for live reloads.
        server = server.with_config_dirs(vec![lone.dir.clone()]);
    }

    server.run().await?;
    Ok(())
}

/// Every project whose sourcemap the server keeps up to date.
///
/// A merged workspace has one config per project, each rooted at its own
/// directory; a single project is its own target.
fn sourcemap_targets(
    workspace: Option<&rovue_core::config::Workspace>,
    project_dir: &std::path::Path,
    config: &RovueConfig,
) -> Vec<(PathBuf, RovueConfig)> {
    match workspace.filter(|workspace| workspace.is_merged()) {
        Some(workspace) => workspace
            .projects
            .iter()
            .map(|project| (project.dir.clone(), project.config.clone()))
            .collect(),
        None => vec![(project_dir.to_path_buf(), config.clone())],
    }
}

/// Write `sourcemap.json` once, then on every relevant change.
///
/// Runs on its own thread: the sync server is the main loop and must not wait
/// for disk work it does not depend on.
fn start_sourcemap_writer(targets: Vec<(PathBuf, RovueConfig)>, json_mode: bool) {
    if targets.is_empty() {
        return;
    }

    std::thread::spawn(move || {
        let outputs: Vec<PathBuf> = targets
            .iter()
            .map(|(dir, _)| dir.join("sourcemap.json"))
            .collect();

        for (dir, config) in &targets {
            let output = dir.join("sourcemap.json");
            if let Err(error) = super::sourcemap::refresh(config, dir, None, &output, false) {
                if !json_mode {
                    eprintln!(
                        "{} Could not write {}: {}",
                        "[serve]".cyan().bold(),
                        output.display(),
                        error
                    );
                }
            }
        }

        let (tx, rx) = mpsc::channel();
        let mut watcher = match RecommendedWatcher::new(tx, Config::default()) {
            Ok(watcher) => watcher,
            Err(error) => {
                if !json_mode {
                    eprintln!(
                        "{} Sourcemap watcher disabled: {}",
                        "[serve]".cyan().bold(),
                        error
                    );
                }
                return;
            }
        };

        for (dir, config) in &targets {
            for path in super::sourcemap::watch_paths(config, dir) {
                if let Err(error) = watcher.watch(&path, RecursiveMode::Recursive) {
                    if !json_mode {
                        eprintln!(
                            "{} Could not watch {}: {}",
                            "[serve]".cyan().bold(),
                            path.display(),
                            error
                        );
                    }
                }
            }
        }

        let debounce = Duration::from_millis(250);
        let mut last_regen = Instant::now();

        loop {
            match rx.recv() {
                Ok(Ok(event)) => {
                    if is_sourcemap_output(&event, &outputs) {
                        continue;
                    }
                    while rx.try_recv().is_ok() {}

                    if last_regen.elapsed() < debounce {
                        continue;
                    }
                    last_regen = Instant::now();

                    for ((dir, config), output) in targets.iter().zip(outputs.iter()) {
                        if let Err(error) =
                            super::sourcemap::refresh(config, dir, None, output, false)
                        {
                            if !json_mode {
                                eprintln!(
                                    "{} Sourcemap update failed: {}",
                                    "[serve]".cyan().bold(),
                                    error
                                );
                            }
                        }
                    }
                }
                Ok(Err(error)) => {
                    if !json_mode {
                        eprintln!("{} Watch error: {}", "[serve]".cyan().bold(), error);
                    }
                }
                Err(_) => break,
            }
        }
    });
}

fn is_sourcemap_output(event: &notify::Event, outputs: &[PathBuf]) -> bool {
    let known: Vec<PathBuf> = outputs
        .iter()
        .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| path.clone()))
        .collect();
    event.paths.iter().all(|path| {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        known.contains(&path)
    })
}
