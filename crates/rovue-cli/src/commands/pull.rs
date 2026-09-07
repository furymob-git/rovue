use anyhow::{anyhow, Result};
use colored::Colorize;
use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::protocol::{SyncAction, SyncPayload};
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub async fn execute(port_override: Option<u16>, json_mode: bool) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config = RovueConfig::load_from_dir(&current_dir)
        .unwrap_or_else(|_| RovueConfig::default_project("RovueProject"));

    let port = port_override.unwrap_or(config.port);
    let url = format!("ws://127.0.0.1:{port}");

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

    let payload = SyncPayload::new(
        SyncAction::ForceOverwriteDisk,
        json!({ "command": "pull" }),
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
            if json_mode {
                println!(
                    "{}",
                    json!({
                        "status": "success",
                        "command": "pull",
                        "data": ack.data,
                        "message": "Roblox Studio instances successfully pulled to disk."
                    })
                );
            } else {
                println!("{} Roblox Studio instances successfully pulled to disk.", "✓".green().bold());
            }
            Ok(())
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err(anyhow!("timed out waiting for pull acknowledgment from Rovue server")),
    }
}
