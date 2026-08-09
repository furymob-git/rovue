use crate::config::{RovueConfig, SyncMode};
use crate::protocol::{SyncAction, SyncPayload};
use crate::sync::SyncEngine;
use crate::watcher::{CoreWatcher, FileChangeEvent};
use crate::yaml::MetaFile;
use crate::{Result, RovueError};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{info, warn};

type Tx = mpsc::UnboundedSender<Message>;

pub struct RovueServer {
    pub config: RovueConfig,
    pub address: String,
    pub port: u16,
    pub watch_dir: PathBuf,
    pub mode_override: Option<SyncMode>,
    pub enable_sourcemap: bool,
    pub verbose: bool,
}

impl RovueServer {
    pub fn new(
        mut config: RovueConfig,
        address: &str,
        port: u16,
        watch_dir: &Path,
        mode_override: Option<SyncMode>,
        enable_sourcemap: bool,
        verbose: bool,
    ) -> Self {
        if let Some(mode) = mode_override {
            config.sync_mode = mode;
        }
        Self {
            config,
            address: address.to_string(),
            port,
            watch_dir: watch_dir.to_path_buf(),
            mode_override,
            enable_sourcemap,
            verbose,
        }
    }

    pub async fn run(self) -> Result<()> {
        let addr_str = format!("{}:{}", self.address, self.port);
        let addr: SocketAddr = addr_str
            .parse()
            .map_err(|e: std::net::AddrParseError| RovueError::Generic(e.to_string()))?;

        let listener = TcpListener::bind(&addr).await?;
        info!("Rovue server running on ws://{}", addr_str);

        let clients: Arc<Mutex<Vec<Tx>>> = Arc::new(Mutex::new(Vec::new()));
        let config_state = Arc::new(Mutex::new(self.config.clone()));
        let sync_engine = SyncEngine::new();

        let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let (file_tx, mut file_rx) = mpsc::unbounded_channel::<FileChangeEvent>();
        let _watcher = CoreWatcher::start_watching(&[self.watch_dir.clone(), current_dir.clone()], file_tx)?;

        let clients_clone = Arc::clone(&clients);
        let config_state_clone = Arc::clone(&config_state);
        let sync_engine_clone = sync_engine.clone();

        tokio::spawn(async move {
            while let Some(event) = file_rx.recv().await {
                let path = match event {
                    FileChangeEvent::Created(ref p)
                    | FileChangeEvent::Modified(ref p)
                    | FileChangeEvent::Removed(ref p) => p,
                };

                let filename = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();

                // Live config reload when rovue.yaml is edited
                if filename == "rovue.yaml" {
                    if let Ok(mut new_config) = RovueConfig::load_from_dir(&current_dir) {
                        if let Some(mode) = self.mode_override {
                            new_config.sync_mode = mode;
                        }
                        info!("Reloaded rovue.yaml configuration!");
                        let mut cfg = config_state_clone.lock().await;
                        *cfg = new_config.clone();

                        let handshake_payload = SyncPayload::new(
                            SyncAction::SyncHandshake,
                            json!({
                                "name": new_config.name,
                                "version": new_config.version,
                                "placeId": new_config.place_id,
                                "syncMode": new_config.sync_mode,
                                "priority": new_config.priority,
                                "sync": new_config.effective_sync_rules()
                            }),
                        );

                        if let Ok(json_str) = serde_json::to_string(&handshake_payload) {
                            let msg = Message::Text(json_str);
                            let mut client_list = clients_clone.lock().await;
                            client_list.retain(|tx| tx.send(msg.clone()).is_ok());
                        }
                    }
                    continue;
                }

                let current_sync_mode = config_state_clone.lock().await.sync_mode;
                if matches!(current_sync_mode, SyncMode::ToDisk | SyncMode::Manual) {
                    continue;
                }

                if let Ok(Some(payload)) = sync_engine_clone.process_file_change(path) {
                    if let Ok(json_str) = serde_json::to_string(&payload) {
                        let msg = Message::Text(json_str);
                        let mut client_list = clients_clone.lock().await;
                        client_list.retain(|tx| tx.send(msg.clone()).is_ok());
                    }
                }
            }
        });

        while let Ok((stream, _)) = listener.accept().await {
            let clients_ref = Arc::clone(&clients);
            let sync_ref = sync_engine.clone();
            let current_cfg = config_state.lock().await.clone();

            tokio::spawn(async move {
                if let Err(e) = handle_connection(stream, clients_ref, sync_ref, current_cfg).await {
                    warn!("Connection error: {}", e);
                }
            });
        }

        Ok(())
    }
}

async fn handle_connection(
    stream: TcpStream,
    clients: Arc<Mutex<Vec<Tx>>>,
    sync_engine: SyncEngine,
    config: RovueConfig,
) -> Result<()> {
    let ws_stream = accept_async(stream)
        .await
        .map_err(|e| RovueError::Generic(e.to_string()))?;

    let (mut ws_sender, mut ws_receiver) = ws_stream.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();

    clients.lock().await.push(tx);

    let handshake_payload = SyncPayload::new(
        SyncAction::SyncHandshake,
        json!({
            "name": config.name,
            "version": config.version,
            "placeId": config.place_id,
            "syncMode": config.sync_mode,
            "priority": config.priority,
            "sync": config.effective_sync_rules()
        }),
    );

    if let Ok(json_str) = serde_json::to_string(&handshake_payload) {
        let _ = ws_sender.send(Message::Text(json_str)).await;
    }

    tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let _ = ws_sender.send(msg).await;
        }
    });

    let sync_mode = config.sync_mode;
    while let Some(Ok(msg)) = ws_receiver.next().await {
        if let Message::Text(text) = msg {
            if let Ok(payload) = serde_json::from_str::<SyncPayload>(&text) {
                if matches!(sync_mode, SyncMode::ToStudio | SyncMode::Manual) {
                    continue;
                }
                handle_incoming_payload(payload, &sync_engine)?;
            }
        }
    }

    Ok(())
}

fn handle_incoming_payload(payload: SyncPayload, sync_engine: &SyncEngine) -> Result<()> {
    match payload.action {
        SyncAction::UpdateScript => {
            if let (Some(path_str), Some(content_str)) = (
                payload.data.get("path").and_then(|v| v.as_str()),
                payload.data.get("content").and_then(|v| v.as_str()),
            ) {
                let dir_path = PathBuf::from(path_str);
                let init_path = dir_path.join("init.luau");

                sync_engine.lock_path(&init_path);
                fs::create_dir_all(&dir_path)?;
                fs::write(init_path, content_str)?;
            }
        }
        SyncAction::UpdateProperty => {
            if let (Some(path_str), Some(prop_str), Some(val)) = (
                payload.data.get("path").and_then(|v| v.as_str()),
                payload.data.get("property").and_then(|v| v.as_str()),
                payload.data.get("value"),
            ) {
                let dir_path = PathBuf::from(path_str);
                let meta_path = dir_path.join("meta.yaml");

                sync_engine.lock_path(&meta_path);
                fs::create_dir_all(&dir_path)?;

                let mut meta = if meta_path.exists() {
                    MetaFile::load_from_file(&meta_path)?
                } else {
                    MetaFile::new("Folder")
                };

                if let Ok(yaml_val) = serde_yaml::to_value(val) {
                    meta.properties.insert(prop_str.to_string(), yaml_val);
                    meta.save_atomic(&meta_path)?;
                }
            }
        }
        _ => {}
    }

    Ok(())
}
