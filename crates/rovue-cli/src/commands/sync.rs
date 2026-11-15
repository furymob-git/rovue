use anyhow::{anyhow, bail, Result};
use colored::Colorize;
use rovue_core::config::RovueConfig;
use rovue_core::protocol::{SyncAction, SyncPayload};
use serde_json::json;
use std::time::Duration;

use super::session::ServerSession;

pub async fn execute(
    direction: &str,
    port_override: Option<u16>,
    no_strip_defaults: bool,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config = RovueConfig::load_from_dir(&current_dir)
        .unwrap_or_else(|_| RovueConfig::default_project(None));

    let port = port_override.unwrap_or(config.port);

    let normalized_dir = direction
        .trim()
        .to_ascii_lowercase()
        .replace(['-', '_'], "");
    let is_to_studio = matches!(normalized_dir.as_str(), "tostudio" | "studio" | "push");
    let is_to_disk = matches!(normalized_dir.as_str(), "todisk" | "disk" | "pull");

    if !is_to_studio && !is_to_disk {
        return Err(anyhow!(
            "invalid sync direction '{}'; expected 'to-studio' (push) or 'to-disk' (pull)",
            direction
        ));
    }

    // A push sends the clean tree; a pull cleans what it just wrote. Either way
    // the operation ends with the disk agreeing with the engine's defaults.
    let mut defaults_cleanup = None;
    if is_to_studio {
        defaults_cleanup =
            super::clean::run_sync_cleanup(&current_dir, &config, !no_strip_defaults, json_mode);
    }

    // Start a server for this sync if none is running, and wait for Studio.
    let mut session = ServerSession::connect(port, &config, true).await?;

    let action = if is_to_studio {
        SyncAction::ForceOverwriteStudio
    } else {
        SyncAction::ForceOverwriteDisk
    };

    let payload = SyncPayload::new(
        action,
        json!({
            "direction": if is_to_studio { "to-studio" } else { "to-disk" },
            "force": true
        }),
    );
    session.send(&payload).await?;
    let ack = session.wait_for_ack(Duration::from_secs(60)).await?;

    if ack.data.get("status").and_then(|value| value.as_str()) == Some("error") {
        bail!(
            "sync failed: {}",
            ack.data
                .get("error")
                .and_then(|value| value.as_str())
                .unwrap_or("unknown server error")
        );
    }

    if is_to_disk {
        defaults_cleanup =
            super::clean::run_sync_cleanup(&current_dir, &config, !no_strip_defaults, json_mode);
    }

    let action_name = if is_to_studio { "to-studio" } else { "to-disk" };
    if json_mode {
        println!(
            "{}",
            json!({
                "status": "success",
                "direction": action_name,
                "data": ack.data,
                "defaultsCleanup": defaults_cleanup,
                "message": if is_to_studio {
                    "Disk project successfully synchronized to Roblox Studio."
                } else {
                    "Roblox Studio instances successfully synchronized to disk."
                }
            })
        );
    } else {
        let desc = if is_to_studio {
            "Disk project successfully pushed to Roblox Studio."
        } else {
            "Roblox Studio instances successfully pulled to disk."
        };
        println!("{} {}", "✓".green().bold(), desc);
    }
    Ok(())
}
