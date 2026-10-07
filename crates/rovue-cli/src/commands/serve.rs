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
    watch_dir: Option<PathBuf>,
    mode_override: Option<SyncMode>,
    no_sourcemap: bool,
    no_reconcile: bool,
    verbose: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let mut config = RovueConfig::load_from_dir(&current_dir)
        .unwrap_or_else(|_| RovueConfig::default_project(None));

    if let Some(mode) = mode_override {
        config.sync_mode = mode;
    }

    // An explicit `--watch-dir` wins; otherwise follow the project's `root`
    // (defaulting to `src`) so custom layouts sync the right directory.
    let watch_dir = watch_dir.unwrap_or_else(|| config.root.clone());

    let active_mode = config.sync_mode;

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "serving",
                "address": address,
                "port": port,
                "syncMode": active_mode.to_string(),
                "watchDir": watch_dir.display().to_string()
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
