use anyhow::Result;
use colored::Colorize;
use rovue_core::config::RovueConfig;
use rovue_core::server::RovueServer;
use serde_json::json;
use std::path::PathBuf;

pub async fn execute(
    port: u16,
    address: String,
    watch_dir: PathBuf,
    no_sourcemap: bool,
    verbose: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config = RovueConfig::load_from_dir(&current_dir)
        .unwrap_or_else(|_| RovueConfig::default_project("RovueGame"));

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "serving",
                "address": address,
                "port": port,
                "watchDir": watch_dir.display().to_string()
            })
        );
    } else {
        println!(
            "{} Starting Rovue WebSocket server on {}:{} watching {}",
            "🚀".cyan(),
            address.bold(),
            port,
            watch_dir.display()
        );
    }

    let server = RovueServer::new(
        config,
        &address,
        port,
        &watch_dir,
        !no_sourcemap,
        verbose,
    );

    server.run().await?;
    Ok(())
}
