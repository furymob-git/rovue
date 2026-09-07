use anyhow::{anyhow, Result};
use colored::Colorize;
use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::protocol::{SyncAction, SyncPayload};
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub async fn execute(
    direction: &str,
    port_override: Option<u16>,
    json_mode: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config = RovueConfig::load_from_dir(&current_dir)
        .unwrap_or_else(|_| RovueConfig::default_project("RovueProject"));

    let port = port_override.unwrap_or(config.port);
    let url = format!("ws://127.0.0.1:{port}");

    let normalized_dir = direction.trim().to_ascii_lowercase().replace(['-', '_'], "");
    let is_to_studio = matches!(normalized_dir.as_str(), "tostudio" | "studio" | "push");
    let is_to_disk = matches!(normalized_dir.as_str(), "todisk" | "disk" | "pull");

    if !is_to_studio && !is_to_disk {
        return Err(anyhow!(
            "invalid sync direction '{}'; expected 'to-studio' (push) or 'to-disk' (pull)",
            direction
        ));
    }

    let (mut ws_stream, _) = match connect_async(&url).await {
        Ok(res) => res,
        Err(e) => {
            return Err(anyhow!(
                "could not connect to Rovue server at {}: {}. Is 'rovue serve' running?",
                url,
                e
            ));
        }
    };

    let action = if is_to_studio {
        SyncAction::ForceOverwriteStudio
    } else {
        SyncAction::ForceOverwriteDisk
    };

    let payload = SyncPayload::new(
        action,
        json!({
            "direction": if is_to_studio { "to-studio" } else { "to-disk" }
        }),
    );

    let json_text = serde_json::to_string(&payload)?;
    ws_stream.send(Message::Text(json_text)).await?;

    let wait_result = timeout(Duration::from_secs(15), async {
        while let Some(msg_result) = ws_stream.next().await {
            match msg_result {
                Ok(Message::Text(text)) => {
                    if let Ok(incoming) = serde_json::from_str::<SyncPayload>(&text) {
                        if incoming.action == SyncAction::Ack {
                            return Ok(incoming);
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => return Err(anyhow!("WebSocket error: {}", e)),
            }
        }
        Err(anyhow!("Connection closed before receiving server acknowledgment"))
    })
    .await;

    match wait_result {
        Ok(Ok(ack)) => {
            let action_name = if is_to_studio { "to-studio" } else { "to-disk" };
            if json_mode {
                println!(
                    "{}",
                    json!({
                        "status": "success",
                        "direction": action_name,
                        "data": ack.data,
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
        Ok(Err(e)) => Err(e),
        Err(_) => {
            Err(anyhow!("timed out waiting for sync acknowledgment from Rovue server"))
        }
    }
}
