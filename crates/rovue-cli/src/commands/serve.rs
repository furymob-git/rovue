use anyhow::Result;
use colored::Colorize;
use rovue_core::config::{RovueConfig, SyncMode};
use rovue_core::server::RovueServer;
use serde_json::json;
use std::path::PathBuf;

pub async fn execute(
    port: u16,
    address: String,
    watch_dir: PathBuf,
    mode_override: Option<SyncMode>,
    no_sourcemap: bool,
    verbose: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let mut config = RovueConfig::load_from_dir(&current_dir)
        .unwrap_or_else(|_| RovueConfig::default_project("RovueProject"));

    if let Some(mode) = mode_override {
        config.sync_mode = mode;
    }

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
    );

    server.run().await?;
    Ok(())
}
