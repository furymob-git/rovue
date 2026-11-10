use anyhow::Result;
use colored::Colorize;
use rovue_core::config::{RovueConfig, SyncMode};
use rovue_core::server::RovueServer;
use serde_json::json;
use std::path::PathBuf;

#[allow(clippy::too_many_arguments)]
pub async fn execute(
    port: u16,
    address: String,
    project: Option<PathBuf>,
    watch_dir: Option<PathBuf>,
    mode_override: Option<SyncMode>,
    no_sourcemap: bool,
    no_reconcile: bool,
    verbose: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;

    // Resolve the project directory and load its config (if any).
    let (project_dir, config, config_found) = if let Some(project) = project.as_ref() {
        let project_dir = current_dir.join(project);
        let config = RovueConfig::load_from_dir(&project_dir).map_err(|_| {
            anyhow::anyhow!(
                "no rovue.yaml or rovue.json found in {}",
                project_dir.display()
            )
        })?;
        (project_dir, config, true)
    } else {
        match RovueConfig::load_from_dir(&current_dir) {
            Ok(config) => (current_dir.clone(), config, true),
            Err(_) => {
                if !json_mode {
                    eprintln!(
                        "{}",
                        format!(
                            "[serve] warning: no rovue.yaml or rovue.json found in {}",
                            current_dir.display()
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
                (
                    current_dir.clone(),
                    RovueConfig::default_project(None),
                    false,
                )
            }
        }
    };

    let mut config = config;

    if let Some(mode) = mode_override {
        config.mode = mode;
    }

    // An explicit `--watch-dir` wins; otherwise follow the project's `root`
    // (resolved against the project directory) so custom layouts sync the right
    // directory.
    let watch_dir = watch_dir.unwrap_or_else(|| project_dir.join(&config.root));

    let active_mode = config.mode;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "serving",
                "address": address,
                "port": port,
                "syncMode": active_mode.to_string(),
                "watchDir": watch_dir.display().to_string(),
                "configFound": config_found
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
    }

    let server = RovueServer::new(
        config,
        &address,
        port,
        &watch_dir,
        mode_override,
        !no_sourcemap,
        verbose,
        !no_reconcile,
    );

    server.run().await?;
    Ok(())
}
