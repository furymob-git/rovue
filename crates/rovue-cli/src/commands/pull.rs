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

    let port = port_override.unwrap_or(config.port);
    // Start a server for this sync if none is running, and wait for Studio so
    // the pull has a snapshot to work with.
    let mut session = ServerSession::connect(port, &config, true).await?;

    let payload = SyncPayload::new(
        SyncAction::ForceOverwriteDisk,
        json!({ "command": "pull", "force": true }),
    );
    session.send(&payload).await?;
    let ack = session.wait_for_ack(Duration::from_secs(60)).await?;

    if ack.data.get("status").and_then(|value| value.as_str()) == Some("error") {
        bail!(
            "pull failed: {}",
            ack.data
                .get("error")
                .and_then(|value| value.as_str())
                .unwrap_or("unknown server error")
        );
    }

    // The server already drops values it knows are defaults, but a file whose
    // class was not in the capture can still carry one. This is the last word
    // before the disk is declared up to date.
    let defaults_cleanup =
        super::clean::run_sync_cleanup(&current_dir, &config, !no_strip_defaults, json_mode);

    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "command": "pull",
                "data": ack.data,
                "defaultsCleanup": defaults_cleanup,
                "message": "Roblox Studio instances successfully pulled to disk."
            })
        );
    } else {
        println!(
            "{} Roblox Studio instances successfully pulled to disk.",
            "✓".green().bold()
        );
    }
    Ok(())
}
