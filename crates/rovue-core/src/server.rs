use crate::config::{RovueConfig, SyncMode};
use crate::parser::ProjectParser;
use crate::protocol::{SyncAction, SyncPayload};
use crate::reflection::ReflectionEngine;
use crate::sync::SyncEngine;
use crate::watcher::{CoreWatcher, FileChangeEvent};
use crate::yaml::MetaFile;
use crate::{Result, RovueError};
use colored::Colorize;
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
        info!(
            "🚀 Starting Rovue WebSocket server on {} [mode: {}] watching {}",
            addr_str,
            self.config.sync_mode,
            self.watch_dir.display()
        );

        let clients: Arc<Mutex<Vec<Tx>>> = Arc::new(Mutex::new(Vec::new()));
        let config_state = Arc::new(Mutex::new(self.config.clone()));
        let sync_engine = SyncEngine::new();

        let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let (file_tx, mut file_rx) = mpsc::unbounded_channel::<FileChangeEvent>();
        let _watcher =
            CoreWatcher::start_watching(&[self.watch_dir.clone(), current_dir.clone()], file_tx)?;

        let clients_clone = Arc::clone(&clients);
        let config_state_clone = Arc::clone(&config_state);
        let sync_engine_clone = sync_engine.clone();
        let watch_dir_clone = self.watch_dir.clone();
        let base_dir_clone = current_dir.clone();
        let verbose_mode = self.verbose;

        tokio::spawn(async move {
            while let Some(event) = file_rx.recv().await {
                let (path, is_removed) = match event {
                    FileChangeEvent::Created(ref p) | FileChangeEvent::Modified(ref p) => {
                        (p, false)
                    }
                    FileChangeEvent::Removed(ref p) => (p, true),
                };

                let filename = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();

                if verbose_mode {
                    println!(
                        "{} File change detected: {} (removed: {})",
                        "👀".blue(),
                        path.display().to_string().dimmed(),
                        is_removed
                    );
                }

                if filename == "rovue.yaml" {
                    if let Ok(mut new_config) = RovueConfig::load_from_dir(&base_dir_clone) {
                        if let Some(mode) = self.mode_override {
                            new_config.sync_mode = mode;
                        }
                        info!("🔄 Reloaded rovue.yaml configuration!");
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

                let current_config = config_state_clone.lock().await.clone();
                if matches!(
                    current_config.sync_mode,
                    SyncMode::ToDisk | SyncMode::Manual
                ) {
                    continue;
                }

                let payload_res = if is_removed {
                    sync_engine_clone.process_file_remove_with_config(
                        path,
                        &watch_dir_clone,
                        &current_config,
                    )
                } else {
                    sync_engine_clone.process_file_change_with_config(
                        path,
                        &watch_dir_clone,
                        &current_config,
                    )
                };

                if let Ok(Some(payload)) = payload_res {
                    let path_desc = payload
                        .data
                        .get("path")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if verbose_mode {
                        println!(
                            "{} [Disk -> Studio] {}: {}",
                            "📤".cyan(),
                            format!("{:?}", payload.action).yellow().bold(),
                            path_desc.bold()
                        );
                    }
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
            let watch_dir_ref = self.watch_dir.clone();
            let verbose = self.verbose;

            tokio::spawn(async move {
                if let Err(e) = handle_connection(
                    stream,
                    clients_ref,
                    sync_ref,
                    current_cfg,
                    watch_dir_ref,
                    verbose,
                )
                .await
                {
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
    watch_dir: PathBuf,
    verbose: bool,
) -> Result<()> {
    let ws_stream = accept_async(stream)
        .await
        .map_err(|e| RovueError::Generic(e.to_string()))?;

    let (mut ws_sender, mut ws_receiver) = ws_stream.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();

    clients.lock().await.push(tx);

    if verbose {
        println!(
            "{} New Roblox Studio WebSocket client connected!",
            "🔌".green()
        );
    }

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

    // Initial sync: Send all current disk nodes to connecting Studio client
    if let Ok(parsed_dom) = ProjectParser::parse_directory(&watch_dir) {
        for node in parsed_dom.nodes.values() {
            let roblox_path = SyncEngine::map_path_to_roblox(&node.path, &watch_dir, &config);

            let create_payload = SyncPayload::new(
                SyncAction::CreateInstance,
                json!({
                    "path": roblox_path,
                    "ClassName": node.class_name,
                    "Properties": SyncEngine::map_instance_properties_to_roblox(
                        &node.properties,
                        &node.class_name,
                        &watch_dir,
                        &config,
                    ),
                    "PropertyTypes": SyncEngine::instance_property_types(
                        &node.properties,
                        &node.class_name,
                    ),
                    "Attributes": node.attributes,
                    "Tags": node.tags
                }),
            );
            if let Ok(json_str) = serde_json::to_string(&create_payload) {
                let _ = ws_sender.send(Message::Text(json_str)).await;
            }

            if let Some(ref script_code) = node.script_content {
                let script_payload = SyncPayload::new(
                    SyncAction::UpdateScript,
                    json!({
                        "path": roblox_path,
                        "content": script_code
                    }),
                );
                if let Ok(json_str) = serde_json::to_string(&script_payload) {
                    let _ = ws_sender.send(Message::Text(json_str)).await;
                }
            }
        }
    }

    tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let _ = ws_sender.send(msg).await;
        }
    });

    let sync_mode = config.sync_mode;
    let config_clone = config.clone();
    let watch_dir_clone = watch_dir.clone();

    while let Some(Ok(msg)) = ws_receiver.next().await {
        if let Message::Text(text) = msg {
            if let Ok(payload) = serde_json::from_str::<SyncPayload>(&text) {
                if matches!(sync_mode, SyncMode::ToStudio | SyncMode::Manual) {
                    continue;
                }
                handle_incoming_payload(
                    payload,
                    &sync_engine,
                    &watch_dir_clone,
                    &config_clone,
                    verbose,
                )?;
            }
        }
    }

    Ok(())
}

fn handle_incoming_payload(
    payload: SyncPayload,
    sync_engine: &SyncEngine,
    watch_dir: &Path,
    config: &RovueConfig,
    verbose: bool,
) -> Result<()> {
    let path_str = payload
        .data
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if verbose {
        println!(
            "{} [Studio -> Disk] {}: {}",
            "📥".green(),
            format!("{:?}", payload.action).yellow().bold(),
            path_str.bold()
        );
    }

    match payload.action {
        SyncAction::UpdateScript => {
            if let (Some(path_str), Some(content_str)) = (
                payload.data.get("path").and_then(|v| v.as_str()),
                payload.data.get("content").and_then(|v| v.as_str()),
            ) {
                let dir_path = SyncEngine::map_roblox_to_disk(path_str, watch_dir, config);
                let init_path = dir_path.join("init.luau");

                sync_engine.lock_path(&dir_path);
                sync_engine.lock_path(&init_path);
                fs::create_dir_all(&dir_path)?;
                fs::write(&init_path, content_str)?;
            }
        }
        SyncAction::CreateInstance | SyncAction::UpdateProperty => {
            if let Some(path_str) = payload.data.get("path").and_then(|v| v.as_str()) {
                let dir_path = SyncEngine::map_roblox_to_disk(path_str, watch_dir, config);
                let meta_path = dir_path.join("meta.yaml");

                sync_engine.lock_path(&dir_path);
                sync_engine.lock_path(&meta_path);
                fs::create_dir_all(&dir_path)?;

                let class_name = payload
                    .data
                    .get("ClassName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Folder");

                let mut meta = if meta_path.exists() {
                    MetaFile::load_from_file(&meta_path)?
                } else {
                    MetaFile::new(class_name)
                };

                meta.class_name = class_name.to_string();

                if let Some(props) = payload.data.get("Properties").and_then(|v| v.as_object()) {
                    let mut mapped_props = props.clone();
                    SyncEngine::map_instance_properties_to_workspace(
                        &mut mapped_props,
                        &meta.class_name,
                        watch_dir,
                        config,
                    );
                    for (k, v) in &mapped_props {
                        if let Ok(yaml_val) = serde_yaml::to_value(v) {
                            let canonical_key =
                                ReflectionEngine::canonicalize_property_name(&meta.class_name, k);
                            ReflectionEngine::upsert_property(
                                &meta.class_name,
                                &mut meta.properties,
                                &canonical_key,
                                yaml_val,
                                true,
                            )?;
                        }
                    }
                }

                if let Some(attrs) = payload.data.get("Attributes").and_then(|v| v.as_object()) {
                    let mut attr_map = meta.attributes.unwrap_or_default();
                    for (k, v) in attrs {
                        if let Ok(yaml_val) = serde_yaml::to_value(v) {
                            attr_map.insert(k.clone(), yaml_val);
                        }
                    }
                    meta.attributes = if attr_map.is_empty() {
                        None
                    } else {
                        Some(attr_map)
                    };
                }

                if let Some(tags) = payload.data.get("Tags").and_then(|v| v.as_array()) {
                    let mut tag_list = Vec::new();
                    for t in tags {
                        if let Some(tag_str) = t.as_str() {
                            tag_list.push(tag_str.to_string());
                        }
                    }
                    meta.tags = if tag_list.is_empty() {
                        None
                    } else {
                        Some(tag_list)
                    };
                }

                meta.save_atomic(&meta_path)?;
            }
        }
        SyncAction::RemoveInstance => {
            if let Some(path_str) = payload.data.get("path").and_then(|v| v.as_str()) {
                let dir_path = SyncEngine::map_roblox_to_disk(path_str, watch_dir, config);
                sync_engine.lock_path(&dir_path);
                if dir_path.exists() {
                    let _ = fs::remove_dir_all(&dir_path);
                }
            }
        }
        SyncAction::RenameInstance => {
            if let (Some(old_path), Some(new_path)) = (
                payload.data.get("oldPath").and_then(|v| v.as_str()),
                payload.data.get("newPath").and_then(|v| v.as_str()),
            ) {
                let old_dir = SyncEngine::map_roblox_to_disk(old_path, watch_dir, config);
                let new_dir = SyncEngine::map_roblox_to_disk(new_path, watch_dir, config);
                sync_engine.lock_path(&old_dir);
                sync_engine.lock_path(&new_dir);
                if old_dir.exists() {
                    let _ = fs::rename(&old_dir, &new_dir);
                }
            }
        }
        _ => {}
    }

    Ok(())
}
