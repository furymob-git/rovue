use anyhow::{bail, Result};
use colored::Colorize;
use rovue_core::config::RovueConfig;
use rovue_core::protocol::{SyncAction, SyncPayload};
use serde_json::json;
use std::time::Duration;

use super::session::ServerSession;

pub async fn execute(
    port_override: Option<u16>,
    no_strip_defaults: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config = RovueConfig::load_from_dir(&current_dir)
        .unwrap_or_else(|_| RovueConfig::default_project(None));

    // Strip before the snapshot is built, so what reaches Studio is the same
    // clean tree the editor writes.
    let defaults_cleanup =
        super::clean::run_sync_cleanup(&current_dir, &config, !no_strip_defaults, json_mode);

    let port = port_override.unwrap_or(config.port);
    // Start a server for this sync if none is running, and wait for Studio.
    let mut session = ServerSession::connect(port, &config, true).await?;

    let payload = SyncPayload::new(
        SyncAction::ForceOverwriteStudio,
        json!({ "command": "push", "force": true }),
    );
    session.send(&payload).await?;
    let ack = session.wait_for_ack(Duration::from_secs(60)).await?;

    if ack.data.get("status").and_then(|value| value.as_str()) == Some("error") {
        bail!(
            "push failed: {}",
            ack.data
                .get("error")
                .and_then(|value| value.as_str())
                .unwrap_or("unknown server error")
        );
    }

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "command": "push",
                "data": ack.data,
                "defaultsCleanup": defaults_cleanup,
                "message": "Disk project successfully pushed to Roblox Studio."
            })
        );
    } else {
        println!(
            "{} Disk project successfully pushed to Roblox Studio.",
            "✓".green().bold()
        );
    }
    Ok(())
}
