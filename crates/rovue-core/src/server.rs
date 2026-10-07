use crate::config::{PriorityOption, RovueConfig, SyncMode};
use crate::parser::ProjectParser;
use crate::protocol::{
    is_compatible_protocol_version, SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION,
};
use crate::reflection::ReflectionEngine;
use crate::sync::SyncEngine;
use crate::watcher::{CoreWatcher, FileChangeEvent};
use crate::yaml::MetaFile;
use crate::{Result, RovueError};
use colored::Colorize;
use futures_util::{SinkExt, StreamExt};
use notify::RecursiveMode;
use serde_json::json;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{info, warn};
use walkdir::WalkDir;

type Tx = mpsc::UnboundedSender<Message>;

pub struct RovueServer {
    pub config: RovueConfig,
    pub address: String,
    pub port: u16,
    pub watch_dir: PathBuf,
    pub mode_override: Option<SyncMode>,
    pub enable_sourcemap: bool,
    pub verbose: bool,
    /// When false, the server never asks Studio to reconcile conflicts. This is
    /// set by forced CLI syncs (`push`/`pull`) so Studio does not open the
    /// diff modal while a manual operation is running.
    pub reconcile: bool,
}

impl RovueServer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        mut config: RovueConfig,
        address: &str,
        port: u16,
        watch_dir: &Path,
        mode_override: Option<SyncMode>,
        enable_sourcemap: bool,
        verbose: bool,
        reconcile: bool,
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
            reconcile,
        }
    }

    pub async fn run(self) -> Result<()> {
        let addr_str = format!("{}:{}", self.address, self.port);
        let addr: SocketAddr = addr_str
            .parse()
            .map_err(|e: std::net::AddrParseError| RovueError::Generic(e.to_string()))?;

        let listener = TcpListener::bind(&addr).await?;
        if self.verbose {
            info!(
                "Starting Rovue WebSocket server on {} [mode: {}] watching {}",
                addr_str,
                self.config.sync_mode,
                self.watch_dir.display()
            );
        }

        let clients: Arc<Mutex<Vec<Tx>>> = Arc::new(Mutex::new(Vec::new()));
        let test_clients: Arc<Mutex<Vec<Tx>>> = Arc::new(Mutex::new(Vec::new()));
        let studio_hello: Arc<Mutex<Option<SyncPayload>>> = Arc::new(Mutex::new(None));
        let latest_studio_snapshot: Arc<Mutex<Option<Vec<crate::diff::StudioInstanceSnapshot>>>> =
            Arc::new(Mutex::new(None));
        let pending_disk_sync: Arc<Mutex<Option<Tx>>> = Arc::new(Mutex::new(None));
        let config_state = Arc::new(Mutex::new(self.config.clone()));
        let sync_engine = SyncEngine::new();

        let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let (file_tx, mut file_rx) = mpsc::unbounded_channel::<FileChangeEvent>();
        // Watch the sync directory recursively. When it lives inside the project
        // root, watch the root only non-recursively so `rovue.yaml` edits are
        // seen without the backend emitting duplicate events for every synced
        // file (which previously produced double Disk -> Studio updates).
        let watch_targets: Vec<(PathBuf, RecursiveMode)> = if self.watch_dir == current_dir {
            vec![(current_dir.clone(), RecursiveMode::Recursive)]
        } else if self.watch_dir.starts_with(&current_dir) {
            vec![
                (self.watch_dir.clone(), RecursiveMode::Recursive),
                (current_dir.clone(), RecursiveMode::NonRecursive),
            ]
        } else {
            vec![
                (self.watch_dir.clone(), RecursiveMode::Recursive),
                (current_dir.clone(), RecursiveMode::Recursive),
            ]
        };
        let _watcher = CoreWatcher::start_watching(&watch_targets, file_tx)?;

        let clients_clone = Arc::clone(&clients);
        let test_clients_clone = Arc::clone(&test_clients);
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
                        "[watch]".blue().bold(),
                        path.display().to_string().dimmed(),
                        is_removed
                    );
                }

                if filename == "rovue.yaml" {
                    if let Ok(mut new_config) = RovueConfig::load_from_dir(&base_dir_clone) {
                        if let Some(mode) = self.mode_override {
                            new_config.sync_mode = mode;
                        }
                        if verbose_mode {
                            info!("Reloaded rovue.yaml configuration!");
                        }
                        let mut cfg = config_state_clone.lock().await;
                        *cfg = new_config.clone();

                        let handshake_payload = SyncPayload::new(
                            SyncAction::SyncHandshake,
                            json!({
                                "protocolVersion": CURRENT_PROTOCOL_VERSION,
                                "name": new_config.project_name(&base_dir_clone),
                                "version": new_config.version,
                                "placeId": new_config.place_id,
                                "syncMode": new_config.sync_mode,
                                "priority": new_config.priority,
                                "syncRoots": new_config.sync_roots,
                                "verbose": verbose_mode,
                                "reconcile": reconcile_enabled(&new_config, self.reconcile),
                                "sync": new_config.effective_sync_rules(),
                                "reflectionProperties": ReflectionEngine::serializable_properties_map()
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
                            "[sync:out]".cyan().bold(),
                            format!("{:?}", payload.action).yellow().bold(),
                            path_desc.bold()
                        );
                    }
                    if let Ok(json_str) = serde_json::to_string(&payload) {
                        let msg = Message::Text(json_str);
                        let mut client_list = clients_clone.lock().await;
                        client_list.retain(|tx| tx.send(msg.clone()).is_ok());
                    }
                    broadcast_test_trace(&test_clients_clone, "DISK_TO_STUDIO", &payload).await;
                }
            }
        });

        while let Ok((stream, _)) = listener.accept().await {
            let clients_ref = Arc::clone(&clients);
            let test_clients_ref = Arc::clone(&test_clients);
            let studio_hello_ref = Arc::clone(&studio_hello);
            let latest_studio_snapshot_ref = Arc::clone(&latest_studio_snapshot);
            let pending_disk_sync_ref = Arc::clone(&pending_disk_sync);
            let sync_ref = sync_engine.clone();
            let config_state_ref = Arc::clone(&config_state);
            let watch_dir_ref = self.watch_dir.clone();
            let project_dir_ref = current_dir.clone();
            let verbose = self.verbose;
            let reconcile = self.reconcile;

            tokio::spawn(async move {
                if let Err(e) = handle_connection(
                    stream,
                    clients_ref,
                    test_clients_ref,
                    studio_hello_ref,
                    latest_studio_snapshot_ref,
                    pending_disk_sync_ref,
                    sync_ref,
                    config_state_ref,
                    watch_dir_ref,
                    project_dir_ref,
                    verbose,
                    reconcile,
                )
                .await
                {
                    if verbose {
                        warn!("Connection error: {}", e);
                    }
                }
            });
        }

        Ok(())
    }
}

/// Reconcile (the Studio diff modal) is only meaningful when the project asks
/// for it. `priority: disk|studio` resolves conflicts automatically, and forced
/// CLI syncs disable it entirely.
fn reconcile_enabled(config: &RovueConfig, server_allows_reconcile: bool) -> bool {
    server_allows_reconcile
        && config.priority == PriorityOption::Ask
        && config.sync_mode == SyncMode::Bidirectional
}

fn sort_node_paths_parent_first(paths: &mut [PathBuf]) {
    paths.sort_by(|left, right| {
        left.components()
            .count()
            .cmp(&right.components().count())
            .then_with(|| left.cmp(right))
    });
}

#[allow(clippy::too_many_arguments)]
async fn handle_connection(
    stream: TcpStream,
    clients: Arc<Mutex<Vec<Tx>>>,
    test_clients: Arc<Mutex<Vec<Tx>>>,
    studio_hello: Arc<Mutex<Option<SyncPayload>>>,
    latest_studio_snapshot: Arc<Mutex<Option<Vec<crate::diff::StudioInstanceSnapshot>>>>,
    pending_disk_sync: Arc<Mutex<Option<Tx>>>,
    sync_engine: SyncEngine,
    config_state: Arc<Mutex<RovueConfig>>,
    watch_dir: PathBuf,
    project_dir: PathBuf,
    verbose: bool,
    reconcile: bool,
) -> Result<()> {
    let config = config_state.lock().await.clone();
    // Projects without a `name:` in `rovue.yaml` are known by their folder.
    let project_name = config.project_name(&project_dir);
    let ws_stream = accept_async(stream)
        .await
        .map_err(|e| RovueError::Generic(e.to_string()))?;

    let (mut ws_sender, mut ws_receiver) = ws_stream.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();

    clients.lock().await.push(tx.clone());

    if verbose {
        println!(
            "{} New Roblox Studio WebSocket client connected!",
            "[connect]".green().bold()
        );
    }

    let handshake_payload = SyncPayload::new(
        SyncAction::SyncHandshake,
        json!({
            "protocolVersion": CURRENT_PROTOCOL_VERSION,
            "name": project_name,
            "version": config.version,
            "placeId": config.place_id,
            "syncMode": config.sync_mode,
            "priority": config.priority,
            "syncRoots": config.sync_roots,
            "verbose": verbose,
            "reconcile": reconcile_enabled(&config, reconcile),
            "sync": config.effective_sync_rules(),
            "reflectionProperties": ReflectionEngine::serializable_properties_map()
        }),
    );

    if let Ok(json_str) = serde_json::to_string(&handshake_payload) {
        let _ = ws_sender.send(Message::Text(json_str)).await;
    }

    // Initial sync: send parents before children. `RovueDom` stores nodes in a
    // HashMap, so iterating over values directly could create a descendant
    // before its parent. The plugin would then create the missing parent as a
    // Folder and keep that class forever (for example, a Part fixture would
    // become an unusable Folder). Keep the initial tree deterministic.
    if let Ok(parsed_dom) = ProjectParser::parse_directory(&watch_dir) {
        let mut node_paths: Vec<PathBuf> = parsed_dom.nodes.keys().cloned().collect();
        sort_node_paths_parent_first(&mut node_paths);

        for node_path in node_paths {
            let Some(node) = parsed_dom.nodes.get(&node_path) else {
                continue;
            };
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
                    "Attributes": node.attributes.clone().unwrap_or_default(),
                    "Tags": node.tags.clone().unwrap_or_default()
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

    // A Studio plugin may connect before the CLI test client. Replay the last
    // Studio hello so `rovue test` can reliably detect an already-connected
    // plugin instead of depending on connection timing.
    if let Some(hello) = studio_hello.lock().await.clone() {
        if let Ok(json_str) = serde_json::to_string(&hello) {
            let _ = ws_sender.send(Message::Text(json_str)).await;
        }
    }

    tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let _ = ws_sender.send(msg).await;
        }
    });

    let watch_dir_clone = watch_dir.clone();
    let mut studio_transaction_id = None;
    let mut registered_as_test_client = false;

    while let Some(Ok(msg)) = ws_receiver.next().await {
        if let Message::Text(text) = msg {
            let parsed = serde_json::from_str::<SyncPayload>(&text);
            if let Ok(payload) = parsed {
                // Reject peers that advertise an incompatible protocol instead
                // of letting them silently corrupt synchronized state.
                if !is_compatible_protocol_version(payload.protocol_version) {
                    if verbose {
                        warn!(
                            "Ignoring payload with incompatible protocol version {} (server {})",
                            payload.protocol_version, CURRENT_PROTOCOL_VERSION
                        );
                    }
                    continue;
                }

                // Re-read the live configuration so `rovue.yaml` edits apply to
                // Studio clients that are already connected.
                let current_config = config_state.lock().await.clone();
                let sync_mode = current_config.sync_mode;
                let config_clone = current_config;

                if payload.source == "TEST_RUNNER" && !registered_as_test_client {
                    test_clients.lock().await.push(tx.clone());
                    registered_as_test_client = true;
                }

                // Roblox log events are diagnostic messages, not filesystem
                // changes. Print their actual content and keep them out of the
                // regular Studio -> Disk sync path.
                if payload.action == SyncAction::LogMessage {
                    if verbose {
                        let level = payload
                            .data
                            .get("level")
                            .and_then(|value| value.as_str())
                            .unwrap_or("INFO");
                        let message = payload
                            .data
                            .get("message")
                            .and_then(|value| value.as_str())
                            .unwrap_or("<empty Roblox log message>");
                        println!(
                            "{} [Studio -> Disk] LogMessage [{}]: {}",
                            "[log]".green().bold(),
                            level.yellow().bold(),
                            message
                        );
                    }
                    continue;
                }

                if payload.action == SyncAction::StudioSnapshot {
                    let chunk_index = payload
                        .data
                        .get("chunkIndex")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1);
                    let total_chunks = payload
                        .data
                        .get("totalChunks")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1);

                    let instances: Vec<crate::diff::StudioInstanceSnapshot> =
                        match payload.data.get("instances") {
                            Some(val) => match serde_json::from_value(val.clone()) {
                                Ok(insts) => insts,
                                Err(e) => {
                                    warn!("Failed to deserialize Studio snapshot instances: {}", e);
                                    Vec::new()
                                }
                            },
                            None => Vec::new(),
                        };

                    let mut snapshot_lock = latest_studio_snapshot.lock().await;
                    if chunk_index == 1 || snapshot_lock.is_none() {
                        *snapshot_lock = Some(instances);
                    } else if let Some(existing) = snapshot_lock.as_mut() {
                        existing.extend(instances);
                    }

                    if chunk_index < total_chunks {
                        continue;
                    }

                    let complete_instances = snapshot_lock.clone().unwrap_or_default();
                    drop(snapshot_lock);

                    if let Some(requester_tx) = pending_disk_sync.lock().await.take() {
                        println!(
                            "{} Applying Roblox Studio snapshot to disk ({} instances)...",
                            "[sync:disk]".cyan().bold(),
                            complete_instances.len()
                        );
                        let ack = overwrite_disk_from_studio(
                            &complete_instances,
                            &watch_dir_clone,
                            &config_clone,
                            &sync_engine,
                        );
                        if let Ok(json_str) = serde_json::to_string(&ack) {
                            let _ = requester_tx.send(Message::Text(json_str));
                        }
                        continue;
                    }

                    // Forced CLI syncs and an automatic conflict policy must
                    // not open Studio's reconciliation modal. Resolve here.
                    if !reconcile_enabled(&config_clone, reconcile) {
                        let ack = match config_clone.priority {
                            PriorityOption::Disk => {
                                overwrite_studio_from_disk(
                                    &clients,
                                    &watch_dir_clone,
                                    &config_clone,
                                )
                                .await?
                            }
                            PriorityOption::Studio => overwrite_disk_from_studio(
                                &complete_instances,
                                &watch_dir_clone,
                                &config_clone,
                                &sync_engine,
                            ),
                            PriorityOption::Ask => continue,
                        };
                        if let Ok(json_str) = serde_json::to_string(&ack) {
                            let _ = tx.send(Message::Text(json_str));
                        }
                        continue;
                    }

                    let parsed_dom =
                        ProjectParser::parse_directory(&watch_dir_clone).unwrap_or_default();
                    let diffs = crate::diff::DiffEngine::compute_diff(
                        &parsed_dom,
                        &complete_instances,
                        &watch_dir_clone,
                        &config_clone,
                    );

                    if diffs.is_empty() {
                        if verbose {
                            println!(
                                "{} Disk and Roblox Studio are already in sync.",
                                "✓".green().bold()
                            );
                        }
                    } else {
                        println!(
                            "{} Detected {} difference(s) between Roblox Studio and disk. Opening reconciliation widget...",
                            "[diff]".yellow().bold(),
                            diffs.len()
                        );
                        let diff_payload = SyncPayload::new(
                            SyncAction::SyncDiffReport,
                            json!({
                                "diffs": diffs,
                                "studioCount": complete_instances.len(),
                                "diskCount": parsed_dom.nodes.len(),
                            }),
                        );
                        if let Ok(json_str) = serde_json::to_string(&diff_payload) {
                            let _ = tx.send(Message::Text(json_str));
                        }
                    }
                    continue;
                }

                if payload.action == SyncAction::ReconcileChoice
                    || payload.action == SyncAction::ForceOverwriteDisk
                    || payload.action == SyncAction::ForceOverwriteStudio
                {
                    let choice = payload
                        .data
                        .get("choice")
                        .and_then(|v| v.as_str())
                        .unwrap_or_else(|| {
                            if payload.action == SyncAction::ForceOverwriteDisk {
                                "KEEP_STUDIO"
                            } else {
                                "KEEP_DISK"
                            }
                        });

                    if choice == "KEEP_STUDIO" {
                        println!(
                            "{} Reconciling: Overwriting disk with Roblox Studio instances...",
                            "[reconcile:disk]".cyan().bold()
                        );
                        let instances = if let Some(instances_val) = payload.data.get("instances") {
                            serde_json::from_value::<Vec<crate::diff::StudioInstanceSnapshot>>(
                                instances_val.clone(),
                            )
                            .ok()
                        } else {
                            None
                        };
                        let instances = match instances {
                            Some(list) => Some(list),
                            None => latest_studio_snapshot.lock().await.clone(),
                        };

                        if let Some(ref inst_list) = instances {
                            let ack = overwrite_disk_from_studio(
                                inst_list,
                                &watch_dir_clone,
                                &config_clone,
                                &sync_engine,
                            );
                            if let Ok(json_str) = serde_json::to_string(&ack) {
                                let _ = tx.send(Message::Text(json_str));
                            }
                        } else {
                            // Request fresh snapshot from Studio clients
                            *pending_disk_sync.lock().await = Some(tx.clone());
                            let req = SyncPayload::new(
                                SyncAction::RequestSnapshot,
                                json!({
                                    "sync": config_clone.effective_sync_rules(),
                                    "syncRoots": config_clone.sync_roots
                                }),
                            );
                            broadcast_payload(&clients, &req).await;
                        }
                    } else if choice == "KEEP_DISK" {
                        match overwrite_studio_from_disk(&clients, &watch_dir_clone, &config_clone)
                            .await
                        {
                            Ok(ack) => {
                                if let Ok(json_str) = serde_json::to_string(&ack) {
                                    let _ = tx.send(Message::Text(json_str));
                                }
                            }
                            Err(e) => {
                                eprintln!(
                                    "{} Failed to update Roblox Studio: {}",
                                    "✗".red().bold(),
                                    e
                                );
                                let ack = SyncPayload::new(
                                    SyncAction::Ack,
                                    json!({
                                        "status": "error",
                                        "action": "FORCE_OVERWRITE_STUDIO",
                                        "error": e.to_string()
                                    }),
                                );
                                if let Ok(json_str) = serde_json::to_string(&ack) {
                                    let _ = tx.send(Message::Text(json_str));
                                }
                            }
                        }
                    }
                    continue;
                }

                // The CLI E2E runner uses the same WebSocket transport as the
                // plugin. These control/result messages must be routed to every
                // connected client and must never be interpreted as file sync.
                if matches!(
                    &payload.action,
                    SyncAction::ClientHello | SyncAction::RunTests | SyncAction::TestResult
                ) {
                    if payload.action == SyncAction::ClientHello && payload.source == "STUDIO" {
                        studio_transaction_id = Some(payload.transaction_id.clone());
                        *studio_hello.lock().await = Some(payload.clone());
                    }
                    broadcast_payload(&clients, &payload).await;
                    continue;
                }
                if matches!(sync_mode, SyncMode::ToStudio | SyncMode::Manual) {
                    continue;
                }
                if payload.source == "STUDIO" {
                    broadcast_test_trace(&test_clients, "STUDIO_TO_DISK", &payload).await;
                }
                handle_incoming_payload(
                    payload,
                    &sync_engine,
                    &watch_dir_clone,
                    &config_clone,
                    verbose,
                )?;
            } else if verbose {
                warn!("Ignoring unreadable sync payload: {}", text);
            }
        }
    }

    if let Some(transaction_id) = studio_transaction_id {
        let mut hello = studio_hello.lock().await;
        if hello
            .as_ref()
            .is_some_and(|payload| payload.transaction_id == transaction_id)
        {
            *hello = None;
        }
    }

    Ok(())
}

async fn broadcast_test_trace(
    clients: &Arc<Mutex<Vec<Tx>>>,
    direction: &str,
    payload: &SyncPayload,
) {
    let mut hasher = DefaultHasher::new();
    payload.data.to_string().hash(&mut hasher);
    let trace = SyncPayload::new(
        SyncAction::TestTrace,
        json!({
            "direction": direction,
            "action": format!("{:?}", payload.action),
            "transactionId": payload.transaction_id,
            "fingerprint": format!("{:016x}", hasher.finish()),
            "path": payload.data.get("path").or_else(|| payload.data.get("oldPath")),
        }),
    );
    let Ok(json_str) = serde_json::to_string(&trace) else {
        return;
    };
    let message = Message::Text(json_str);
    let mut client_list = clients.lock().await;
    client_list.retain(|tx| tx.send(message.clone()).is_ok());
}

async fn broadcast_payload(clients: &Arc<Mutex<Vec<Tx>>>, payload: &SyncPayload) {
    let Ok(json_str) = serde_json::to_string(payload) else {
        return;
    };
    let message = Message::Text(json_str);
    let mut client_list = clients.lock().await;
    client_list.retain(|tx| tx.send(message.clone()).is_ok());
}

/// Push the entire disk project into Studio, creating or updating every
/// instance. Used by `push`, forced reconcile, and `priority: disk`.
async fn overwrite_studio_from_disk(
    clients: &Arc<Mutex<Vec<Tx>>>,
    watch_dir: &Path,
    config: &RovueConfig,
) -> Result<SyncPayload> {
    let parsed_dom = ProjectParser::parse_directory(watch_dir)?;
    let mut node_paths: Vec<PathBuf> = parsed_dom.nodes.keys().cloned().collect();
    sort_node_paths_parent_first(&mut node_paths);

    let total = node_paths.len() as u64;
    let pb = if total > 0 {
        let pb = indicatif::ProgressBar::new(total);
        pb.set_style(
            indicatif::ProgressStyle::default_bar()
                .template("{prefix:.blue.bold} [{bar:30.blue/cyan}] {pos}/{len} ({percent}%) {msg}")
                .unwrap_or_else(|_| indicatif::ProgressStyle::default_bar())
                .progress_chars("━╾─"),
        );
        pb.set_prefix("[sync:studio]");
        Some(pb)
    } else {
        None
    };

    for node_path in &node_paths {
        if let Some(node) = parsed_dom.nodes.get(node_path) {
            let roblox_path = SyncEngine::map_path_to_roblox(&node.path, watch_dir, config);
            if let Some(ref pb) = pb {
                pb.set_message(roblox_path.clone());
            }
            let create_payload = SyncPayload::new(
                SyncAction::CreateInstance,
                json!({
                    "path": roblox_path,
                    "ClassName": node.class_name,
                    "Properties": SyncEngine::map_instance_properties_to_roblox(
                        &node.properties,
                        &node.class_name,
                        watch_dir,
                        config,
                    ),
                    "PropertyTypes": SyncEngine::instance_property_types(
                        &node.properties,
                        &node.class_name,
                    ),
                    "Attributes": node.attributes.clone().unwrap_or_default(),
                    "Tags": node.tags.clone().unwrap_or_default(),
                    "force": true
                }),
            );
            if let Ok(json_str) = serde_json::to_string(&create_payload) {
                let message = Message::Text(json_str);
                let mut client_list = clients.lock().await;
                client_list.retain(|client_tx| client_tx.send(message.clone()).is_ok());
            }
            if let Some(ref script_code) = node.script_content {
                let script_payload = SyncPayload::new(
                    SyncAction::UpdateScript,
                    json!({
                        "path": roblox_path,
                        "content": script_code,
                        "force": true
                    }),
                );
                if let Ok(json_str) = serde_json::to_string(&script_payload) {
                    let message = Message::Text(json_str);
                    let mut client_list = clients.lock().await;
                    client_list.retain(|client_tx| client_tx.send(message.clone()).is_ok());
                }
            }
        }
        if let Some(ref pb) = pb {
            pb.inc(1);
        }
    }
    if let Some(pb) = pb {
        pb.finish_and_clear();
    }

    println!(
        "{} Roblox Studio successfully updated from disk.",
        "✓".green().bold()
    );
    Ok(SyncPayload::new(
        SyncAction::Ack,
        json!({
            "status": "success",
            "action": "FORCE_OVERWRITE_STUDIO",
            "nodesCount": total
        }),
    ))
}

/// Overwrite disk with a Studio snapshot. Used by `pull`, forced reconcile, and
/// `priority: studio`.
fn overwrite_disk_from_studio(
    instances: &[crate::diff::StudioInstanceSnapshot],
    watch_dir: &Path,
    config: &RovueConfig,
    sync_engine: &SyncEngine,
) -> SyncPayload {
    match crate::diff::DiffEngine::apply_studio_snapshot_to_disk(
        instances,
        watch_dir,
        config,
        Some(sync_engine),
    ) {
        Ok(()) => {
            println!(
                "{} Disk successfully updated from Roblox Studio.",
                "✓".green().bold()
            );
            SyncPayload::new(
                SyncAction::Ack,
                json!({
                    "status": "success",
                    "action": "FORCE_OVERWRITE_DISK",
                    "instancesCount": instances.len()
                }),
            )
        }
        Err(e) => {
            eprintln!(
                "{} Failed to apply snapshot to disk: {}",
                "✗".red().bold(),
                e
            );
            SyncPayload::new(
                SyncAction::Ack,
                json!({
                    "status": "error",
                    "action": "FORCE_OVERWRITE_DISK",
                    "error": e.to_string()
                }),
            )
        }
    }
}

fn rewrite_instance_references(
    sync_engine: &SyncEngine,
    watch_dir: &Path,
    config: &RovueConfig,
    old_path: &str,
    new_path: Option<&str>,
    transaction_id: &str,
) -> Result<()> {
    let old_reference = SyncEngine::instance_reference_to_workspace(old_path, watch_dir, config);
    let new_reference =
        new_path.map(|path| SyncEngine::instance_reference_to_workspace(path, watch_dir, config));
    if old_reference.is_empty() || new_reference.as_deref() == Some(old_reference.as_str()) {
        return Ok(());
    }

    for entry in WalkDir::new(watch_dir)
        .into_iter()
        .filter_map(|entry| entry.ok())
    {
        if !entry.file_type().is_file() || entry.file_name() != "meta.yaml" {
            continue;
        }
        let path = entry.path();
        let mut meta = match MetaFile::load_from_file(path) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        let mut changed = false;
        for (property, value) in &mut meta.properties {
            if ReflectionEngine::get_property_type(&meta.class_name, property).as_deref()
                != Some("Instance")
            {
                continue;
            }
            let Some(reference) = value.as_str() else {
                continue;
            };
            if reference == old_reference || reference.starts_with(&format!("{old_reference}/")) {
                let suffix = reference.strip_prefix(&old_reference).unwrap_or("");
                *value = serde_yaml::Value::String(match new_reference.as_deref() {
                    Some(new_reference) => format!("{new_reference}{suffix}"),
                    None => String::new(),
                });
                changed = true;
            }
        }
        if changed {
            sync_engine.lock_path_with_transaction(path, transaction_id);
            meta.save_atomic(path)?;
            sync_engine.lock_path_with_transaction(path, transaction_id);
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

    let class_name = payload
        .data
        .get("ClassName")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if class_name == "Player" {
        return Ok(());
    }

    // A Studio path outside every sync rule has no disk counterpart: the
    // permissive fallback mapping would write it next to the project files (a
    // scoped project once pulled the whole place into `src/`). A rename is still
    // applied when either side belongs to the project, so moving an instance out
    // of scope cleans up its disk copy.
    if !crate::diff::path_is_in_sync_scope(path_str, config) {
        let old_path_in_scope = payload
            .data
            .get("oldPath")
            .and_then(|value| value.as_str())
            .is_some_and(|old| crate::diff::path_is_in_sync_scope(old, config));
        if !old_path_in_scope {
            if verbose {
                warn!(
                    "Ignoring Studio path outside the project's sync rules: {}",
                    path_str
                );
            }
            return Ok(());
        }
    }

    if verbose {
        println!(
            "{} [Studio -> Disk] {}: {}",
            "[sync:in]".green().bold(),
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

                sync_engine.lock_path_with_transaction(&dir_path, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&init_path, &payload.transaction_id);
                fs::create_dir_all(&dir_path)?;
                fs::write(&init_path, content_str)?;
                sync_engine.lock_path_with_transaction(&dir_path, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&init_path, &payload.transaction_id);
            }
        }
        SyncAction::CreateInstance | SyncAction::UpdateProperty => {
            if let Some(path_str) = payload.data.get("path").and_then(|v| v.as_str()) {
                let dir_path = SyncEngine::map_roblox_to_disk(path_str, watch_dir, config);
                let meta_path = dir_path.join("meta.yaml");

                sync_engine.lock_path_with_transaction(&dir_path, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&meta_path, &payload.transaction_id);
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
                        let json_value = serde_json::to_value(v)?;
                        let (normalized_key, normalized_value) =
                            ReflectionEngine::normalize_script_property(
                                &meta.class_name,
                                k,
                                &json_value,
                            );
                        if let Ok(yaml_val) = serde_yaml::to_value(normalized_value) {
                            let canonical_key = ReflectionEngine::canonicalize_property_name(
                                &meta.class_name,
                                &normalized_key,
                            );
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

                if payload.data.get("Attributes").is_some()
                    || payload.data.get("RemovedAttributes").is_some()
                {
                    let mut attr_map = meta.attributes.unwrap_or_default();
                    if let Some(attrs) = payload.data.get("Attributes").and_then(|v| v.as_object())
                    {
                        for (k, v) in attrs {
                            if let Ok(yaml_val) = serde_yaml::to_value(v) {
                                attr_map.insert(k.clone(), yaml_val);
                            }
                        }
                    }
                    if let Some(removed) = payload
                        .data
                        .get("RemovedAttributes")
                        .and_then(|v| v.as_array())
                    {
                        for name in removed.iter().filter_map(|value| value.as_str()) {
                            attr_map.remove(name);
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
                sync_engine.lock_path_with_transaction(&dir_path, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&meta_path, &payload.transaction_id);
            }
        }
        SyncAction::RemoveInstance => {
            if let Some(path_str) = payload.data.get("path").and_then(|v| v.as_str()) {
                let dir_path = SyncEngine::map_roblox_to_disk(path_str, watch_dir, config);
                sync_engine.lock_path_with_transaction(&dir_path, &payload.transaction_id);
                if dir_path.exists() {
                    rewrite_instance_references(
                        sync_engine,
                        watch_dir,
                        config,
                        path_str,
                        None,
                        &payload.transaction_id,
                    )?;
                    let _ = fs::remove_dir_all(&dir_path);
                    sync_engine.lock_path_with_transaction(&dir_path, &payload.transaction_id);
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
                sync_engine.lock_path_with_transaction(&old_dir, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&new_dir, &payload.transaction_id);
                if old_dir.exists() {
                    fs::create_dir_all(new_dir.parent().unwrap_or_else(|| Path::new(".")))?;
                    fs::rename(&old_dir, &new_dir)?;
                    rewrite_instance_references(
                        sync_engine,
                        watch_dir,
                        config,
                        old_path,
                        Some(new_path),
                        &payload.transaction_id,
                    )?;
                    sync_engine.lock_path_with_transaction(&old_dir, &payload.transaction_id);
                    sync_engine.lock_path_with_transaction(&new_dir, &payload.transaction_id);
                }
            }
        }
        _ => {}
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::sort_node_paths_parent_first;
    use std::path::PathBuf;

    #[test]
    fn initial_sync_orders_parents_before_children() {
        let mut paths = vec![
            PathBuf::from("src/Folder/Part/TestScript"),
            PathBuf::from("src"),
            PathBuf::from("src/Folder"),
            PathBuf::from("src/Folder/Part"),
        ];

        sort_node_paths_parent_first(&mut paths);

        assert_eq!(paths[0], PathBuf::from("src"));
        assert_eq!(paths[1], PathBuf::from("src/Folder"));
        assert_eq!(paths[2], PathBuf::from("src/Folder/Part"));
        assert_eq!(paths[3], PathBuf::from("src/Folder/Part/TestScript"));
    }
}
