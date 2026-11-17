use crate::config::{ModelWrite, PriorityOption, RovueConfig, SyncMode};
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
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::hash::{Hash, Hasher};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};
use walkdir::WalkDir;

/// Bounded per-client outbound queue.
///
/// A bounded channel is what turns an unresponsive Studio into a detectable,
/// evictable condition instead of an unbounded memory leak. An unbounded
/// sender can never fail, so `retain(|tx| tx.send(..).is_ok())` could never
/// remove anything, and every Studio reconnect leaked a forward task, a socket
/// and a registry entry.
type Tx = mpsc::Sender<Message>;

/// Per-client queue capacity. Deep enough to absorb a burst — an initial tree
/// push, a save storm — without evicting a client that is merely busy; shallow
/// enough that a genuinely stuck socket is caught on the next broadcast.
const CLIENT_CHANNEL_CAPACITY: usize = 256;

/// Bounded capacity of the watcher -> sync-task event channel. The producer
/// runs on the notify thread and must never block, so a full queue is handled
/// by coalescing (see `watcher.rs`) rather than by waiting.
const FILE_EVENT_CHANNEL_CAPACITY: usize = 1024;

/// Liveness probe cadence for an idle client. A Lua Studio plugin and a Rust
/// CLI test client both answer a WebSocket ping at the transport layer, so a
/// closed or half-open connection is discovered even when no payload flows.
const CLIENT_PING_INTERVAL: Duration = Duration::from_secs(15);

/// Identifies one registered connection for its whole lifetime. Assigned
/// monotonically so a reconnecting client never inherits the id (or the stale
/// queue) of the connection it replaced.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct ClientId(u64);

impl ClientId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        ClientId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// One entry in a client registry: the bounded outbound queue plus the handle
/// needed to stop the task draining it.
///
/// The abort handle is load-bearing. Dropping the sender alone does not free
/// the socket: the forward task holds its own sender clone and parks forever on
/// `rx.recv()`, so only aborting the task actually releases the socket and the
/// registry entry.
struct ClientEntry {
    tx: Tx,
    abort: tokio::task::AbortHandle,
}

/// The set of connected clients, keyed by connection so removal is exact.
///
/// A `std::sync::Mutex` is deliberate: it is only ever held for a synchronous
/// map operation, never across an `.await`. That keeps the RAII removal guard
/// sound (`Drop` cannot await) and lets `broadcast` snapshot the senders and
/// release the lock before touching any queue.
#[derive(Default)]
struct ClientRegistry {
    entries: StdMutex<HashMap<ClientId, ClientEntry>>,
}

impl ClientRegistry {
    fn new() -> Self {
        Self::default()
    }

    /// Recover the guard from a poisoned mutex instead of cascading one
    /// unrelated panic into every later broadcast.
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<ClientId, ClientEntry>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn insert(&self, id: ClientId, tx: Tx, abort: tokio::task::AbortHandle) {
        self.lock().insert(id, ClientEntry { tx, abort });
    }

    /// Queue one message for a single client, if it is still registered.
    fn send_to(&self, id: ClientId, message: Message) {
        if let Some(entry) = self.lock().get(&id) {
            let _ = entry.tx.try_send(message);
        }
    }

    /// Drop a client and stop its forward task. Idempotent: removing an
    /// already-evicted id is a no-op, so the RAII guard can always remove both
    /// registries safely.
    fn remove(&self, id: ClientId) -> Option<ClientEntry> {
        let entry = self.lock().remove(&id);
        if let Some(ref entry) = entry {
            entry.abort.abort();
        }
        entry
    }

    /// Fan one message out to every client without ever holding the registry
    /// lock across a send.
    ///
    /// A `try_send` failure means the client's bounded queue is full (`Full`) or
    /// its forward task is gone (`Closed`): either way the client is dead or too
    /// far behind, so it is evicted here and will resync on reconnect. Blocking
    /// on a slow client would stall the watcher thread and every other session —
    /// exactly the failure this replaces.
    fn broadcast(&self, message: Message) {
        let recipients: Vec<(ClientId, Tx)> = {
            let entries = self.lock();
            entries
                .iter()
                .map(|(id, entry)| (*id, entry.tx.clone()))
                .collect()
        };
        for (id, tx) in recipients {
            if let Err(error) = tx.try_send(message.clone()) {
                warn!(
                    "Dropping unresponsive client {} ({}); it will resync on reconnect",
                    id.0, error
                );
                self.remove(id);
            }
        }
    }
}

/// Fan a payload out to every client, waiting for room in a full queue.
///
/// A bulk push (an initial tree, a mirror of a whole project) is hundreds of
/// instances in a row. The plugin applies each one in Studio, so its queue is
/// legitimately full for a moment; `broadcast` treats that as a dead client and
/// evicts Studio in the middle of the push, after which nothing syncs at all.
/// Waiting here is backpressure, not a stall: only a connection whose forward
/// task is gone, or one that stops draining for 30 seconds, is dropped.
async fn broadcast_paced(clients: &Arc<ClientRegistry>, payload: &SyncPayload) {
    let Ok(json_str) = serde_json::to_string(payload) else {
        return;
    };
    let recipients: Vec<(ClientId, Tx)> = {
        let entries = clients.lock();
        entries
            .iter()
            .map(|(id, entry)| (*id, entry.tx.clone()))
            .collect()
    };
    for (id, tx) in recipients {
        match tokio::time::timeout(
            Duration::from_secs(30),
            tx.send(Message::Text(json_str.clone())),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                warn!(
                    "Dropping disconnected client {} ({}); it will resync on reconnect",
                    id.0, error
                );
                clients.remove(id);
            }
            Err(_) => {
                warn!("Dropping client {} that did not consume its queue", id.0);
                clients.remove(id);
            }
        }
    }
}

/// Best-effort reply to a single client.
///
/// `try_send` keeps the receive loop from parking on a client that stopped
/// reading: a full queue is the same eviction signal `broadcast` acts on, and a
/// dropped ack is recoverable because the client resyncs on reconnect.
fn reply(tx: &Tx, message: Message) {
    if let Err(error) = tx.try_send(message) {
        warn!("Could not reply to a client: {}", error);
    }
}

/// Removes this session's registry entries when the connection handler exits —
/// normally, early via `?`, or while unwinding from a panic.
///
/// Owning the removal in `Drop` closes every exit path at once. Without it, an
/// early return or a panic would strand the entry (and its socket) forever,
/// which is how a reconnect loop leaked a task per connection.
struct ClientGuard {
    id: ClientId,
    clients: Arc<ClientRegistry>,
    test_clients: Arc<ClientRegistry>,
    active_studio: Arc<StdMutex<Option<ActiveStudio>>>,
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.clients.remove(self.id);
        // The same session may also be registered as a test client; the id is
        // shared, so the same entry can never be left behind.
        self.test_clients.remove(self.id);
        // Release the Studio lease so the next plugin that connects is not
        // mistaken for a second, unwanted session.
        let mut lease = self
            .active_studio
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if lease
            .as_ref()
            .is_some_and(|active| active.client_id == self.id)
        {
            *lease = None;
        }
    }
}

/// The one Studio connection allowed to sync. Two plugins (a Creator Store
/// copy and a local build) would otherwise both apply every change, doubling
/// each edit in the place. The newest plugin wins; between equal versions the
/// first connection keeps the slot, so a second copy never steals a running
/// session on connect.
#[derive(Clone, Debug)]
struct ActiveStudio {
    client_id: ClientId,
    plugin_version: String,
}

/// Compare dotted numeric versions (`0.1.6`, `v0.1.6`, `0.1.6-dev`). A version
/// that cannot be parsed never displaces a parseable one.
fn plugin_version_is_newer(candidate: &str, current: &str) -> bool {
    fn parse(version: &str) -> Option<Vec<u64>> {
        let core = version
            .trim()
            .trim_start_matches('v')
            .split(['-', '+'])
            .next()?;
        let parts = core
            .split('.')
            .map(str::parse::<u64>)
            .collect::<std::result::Result<Vec<_>, _>>()
            .ok()?;
        if parts.is_empty() {
            None
        } else {
            Some(parts)
        }
    }

    let (Some(candidate), Some(current)) = (parse(candidate), parse(current)) else {
        return false;
    };
    let length = candidate.len().max(current.len());
    for index in 0..length {
        let left = candidate.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

/// The outcome of asking for the single Studio slot.
struct StudioClaim {
    /// Whether this connection now owns the slot.
    won: bool,
    /// The version of the session the slot held on the other side of the
    /// decision: the displaced owner when this connection won, the current
    /// owner when it lost.
    active_version: Option<String>,
    /// The session this connection displaced, if any. It is removed by the
    /// caller after the notice has had a chance to reach it.
    previous_client_id: Option<ClientId>,
}

fn claim_studio_session(
    active: &StdMutex<Option<ActiveStudio>>,
    client_id: ClientId,
    plugin_version: &str,
) -> StudioClaim {
    let mut lease = active
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match lease.clone() {
        None => {
            *lease = Some(ActiveStudio {
                client_id,
                plugin_version: plugin_version.to_string(),
            });
            StudioClaim {
                won: true,
                active_version: None,
                previous_client_id: None,
            }
        }
        Some(current) if current.client_id == client_id => {
            if let Some(slot) = lease.as_mut() {
                slot.plugin_version = plugin_version.to_string();
            }
            StudioClaim {
                won: true,
                active_version: None,
                previous_client_id: None,
            }
        }
        Some(current) if plugin_version_is_newer(plugin_version, &current.plugin_version) => {
            *lease = Some(ActiveStudio {
                client_id,
                plugin_version: plugin_version.to_string(),
            });
            StudioClaim {
                won: true,
                active_version: Some(current.plugin_version),
                previous_client_id: Some(current.client_id),
            }
        }
        Some(current) => StudioClaim {
            won: false,
            active_version: Some(current.plugin_version),
            previous_client_id: None,
        },
    }
}

/// How long a file's last broadcast payload is remembered for duplicate
/// suppression. The decision itself is made on the file content, so this only
/// bounds how much memory the bookkeeping can use.
const DUPLICATE_PAYLOAD_WINDOW: Duration = Duration::from_secs(30);

/// What a payload actually changes on the wire (its transaction id is fresh on
/// every new payload, so it cannot be part of the comparison).
fn change_key(payload: &SyncPayload) -> String {
    format!("{:?}|{:?}", payload.action, payload.data)
}

/// True when a watcher notification should be forwarded to Studio.
///
/// One file write produces several notifications on Windows, so a repeat of the
/// last change for the same file (identical action, data and content) is
/// dropped. A file edited back to an earlier value still gets through, because
/// the content fingerprint recorded in between no longer matches.
fn should_forward_change(
    seen: &mut HashMap<PathBuf, (String, Option<u64>, Instant)>,
    path: &Path,
    change: String,
) -> bool {
    let now = Instant::now();
    seen.retain(|_, (_, _, emitted_at)| now.duration_since(*emitted_at) < DUPLICATE_PAYLOAD_WINDOW);

    let fingerprint = SyncEngine::file_fingerprint(path);
    // A deleted file reports no fingerprint. Keying the duplicate window on
    // `None == None` dropped legitimate repeat removals inside the window, so
    // only apply duplicate suppression to files that still exist.
    if fingerprint.is_some()
        && seen.get(path).is_some_and(|(last, last_fingerprint, _)| {
            *last == change && *last_fingerprint == fingerprint
        })
    {
        return false;
    }

    seen.insert(path.to_path_buf(), (change, fingerprint, now));
    true
}

const MAX_SNAPSHOT_CHUNKS: u64 = 10_000;
const MAX_SNAPSHOT_INSTANCES: usize = 250_000;

/// Pure accumulator for a Studio snapshot streamed over multiple WebSocket
/// chunks. One instance per connection gives single-flight; chunks are
/// deduplicated by index and an assembly only finishes once every index in
/// `1..=total_chunks` is present.
#[derive(Clone, Default)]
pub struct SnapshotChunk {
    pub snapshot_id: Option<String>,
    pub chunk_index: u64,
    pub total_chunks: u64,
    pub instances: Vec<crate::diff::StudioInstanceSnapshot>,
}

#[derive(Clone, Default)]
pub struct SnapshotAssembly {
    snapshot_id: Option<String>,
    total_chunks: u64,
    chunks: BTreeMap<u64, Vec<crate::diff::StudioInstanceSnapshot>>,
    instance_count: usize,
}

#[derive(thiserror::Error, Debug)]
pub enum SnapshotAssemblyError {
    #[error("snapshot id mismatch; chunk discarded")]
    IdMismatch,
    #[error("chunk index {index} is out of range for {total} chunks")]
    BadChunkIndex { index: u64, total: u64 },
    #[error("too many snapshot chunks: {0} exceeds the limit")]
    TooManyChunks(u64),
    #[error("too many snapshot instances: {0} exceeds the limit")]
    TooManyInstances(usize),
    #[error("snapshot is incomplete ({have}/{total} chunks)")]
    Incomplete { have: usize, total: u64 },
}

impl SnapshotAssembly {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &mut self,
        snapshot_id: Option<String>,
        chunk_index: u64,
        total_chunks: u64,
        instances: Vec<crate::diff::StudioInstanceSnapshot>,
    ) -> std::result::Result<(), SnapshotAssemblyError> {
        if total_chunks == 0 {
            return Err(SnapshotAssemblyError::BadChunkIndex {
                index: chunk_index,
                total: total_chunks,
            });
        }
        if total_chunks > MAX_SNAPSHOT_CHUNKS {
            return Err(SnapshotAssemblyError::TooManyChunks(total_chunks));
        }
        if chunk_index == 0 || chunk_index > total_chunks {
            return Err(SnapshotAssemblyError::BadChunkIndex {
                index: chunk_index,
                total: total_chunks,
            });
        }
        if self.total_chunks != 0 && total_chunks != self.total_chunks && total_chunks > 0 {
            // Accept the latest stated total (still capped above).
            self.total_chunks = total_chunks;
        } else if self.total_chunks == 0 {
            self.total_chunks = total_chunks;
        }

        if let Some(id) = snapshot_id.as_ref() {
            if let Some(existing) = self.snapshot_id.as_ref() {
                if existing != id {
                    // Discard chunks from a different snapshot id. Reported as a
                    // successful no-op so callers can keep going.
                    return Ok(());
                }
            } else {
                self.snapshot_id = Some(id.clone());
            }
        }

        // Deduplicate repeated chunk indices without double-appending.
        if self.chunks.contains_key(&chunk_index) {
            return Ok(());
        }

        if self.chunks.len() >= MAX_SNAPSHOT_CHUNKS as usize {
            return Err(SnapshotAssemblyError::TooManyChunks(
                self.chunks.len() as u64 + 1,
            ));
        }
        if self.instance_count + instances.len() > MAX_SNAPSHOT_INSTANCES {
            return Err(SnapshotAssemblyError::TooManyInstances(
                self.instance_count + instances.len(),
            ));
        }

        self.instance_count += instances.len();
        self.chunks.insert(chunk_index, instances);
        Ok(())
    }

    /// Variant allowing the snapshot id to be passed last.
    pub fn push_with_id_last(
        &mut self,
        chunk_index: u64,
        total_chunks: u64,
        instances: Vec<crate::diff::StudioInstanceSnapshot>,
        snapshot_id: Option<String>,
    ) -> std::result::Result<(), SnapshotAssemblyError> {
        self.push(snapshot_id, chunk_index, total_chunks, instances)
    }

    /// Variant allowing the snapshot id to be omitted; treated as "no id".
    pub fn push_instances(
        &mut self,
        chunk_index: u64,
        total_chunks: u64,
        instances: Vec<crate::diff::StudioInstanceSnapshot>,
    ) -> std::result::Result<(), SnapshotAssemblyError> {
        self.push(None, chunk_index, total_chunks, instances)
    }

    pub fn push_chunk(
        &mut self,
        chunk: SnapshotChunk,
    ) -> std::result::Result<(), SnapshotAssemblyError> {
        self.push(
            chunk.snapshot_id,
            chunk.chunk_index,
            chunk.total_chunks,
            chunk.instances,
        )
    }

    pub fn is_complete(&self) -> bool {
        if self.total_chunks == 0 {
            return false;
        }
        (1..=self.total_chunks).all(|i| self.chunks.contains_key(&i))
    }

    pub fn finish(
        &mut self,
    ) -> std::result::Result<Vec<crate::diff::StudioInstanceSnapshot>, SnapshotAssemblyError> {
        if !self.is_complete() {
            return Err(SnapshotAssemblyError::Incomplete {
                have: self.chunks.len(),
                total: self.total_chunks,
            });
        }
        let mut all = Vec::with_capacity(self.instance_count);
        for i in 1..=self.total_chunks {
            if let Some(chunk) = self.chunks.get(&i) {
                all.extend(chunk.clone());
            }
        }
        // Reset so the assembly can be reused.
        self.chunks.clear();
        self.instance_count = 0;
        self.total_chunks = 0;
        self.snapshot_id = None;
        Ok(all)
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.instance_count = 0;
        self.total_chunks = 0;
        self.snapshot_id = None;
    }
}

pub struct RovueServer {
    pub config: RovueConfig,
    pub address: String,
    pub port: u16,
    pub watch_dir: PathBuf,
    pub mode_override: Option<SyncMode>,
    /// Whether `sourcemap.json` should be generated for this session.
    ///
    /// Generation itself lives in the CLI `serve` command: the server only
    /// carries the flag so callers and tests can assert it. Keeping the field
    /// (rather than dropping it) preserves the constructor signature used
    /// throughout the workspace.
    pub enable_sourcemap: bool,
    pub verbose: bool,
    /// When false, the server never asks Studio to reconcile conflicts. This is
    /// set by forced CLI syncs (`push`/`pull`) so Studio does not open the
    /// diff modal while a manual operation is running.
    pub reconcile: bool,
    /// Root of a multi-project workspace. When set, `rovue.yaml` edits reload
    /// the merged rule set from this directory instead of the working dir.
    pub workspace_root: Option<PathBuf>,
    /// Absolute directories a merged workspace syncs (one per project rule).
    /// When empty, the server syncs `watch_dir` as a single project.
    pub sync_sources: Vec<PathBuf>,
    /// Project directories whose `rovue.yaml` must be watched for reloads.
    pub config_dirs: Vec<PathBuf>,
    /// True for the short-lived server a forced `push`/`pull`/`sync` starts.
    ///
    /// Such a server must not act on connect: the command that started it sends
    /// the transfer it wants immediately afterwards, and acting first would race
    /// it. A long-running `serve --no-reconcile` is *not* headless; it still
    /// applies the project's mode and priority on connect.
    pub headless: bool,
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
            config.mode = mode;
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
            workspace_root: None,
            sync_sources: Vec::new(),
            config_dirs: Vec::new(),
            headless: false,
        }
    }

    /// Serve the merged rule set discovered under `root` (several projects).
    pub fn with_workspace_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.workspace_root = Some(root.into());
        self
    }

    /// Restrict disk sync to these absolute source directories instead of the
    /// whole watch directory.
    pub fn with_sync_sources(mut self, sources: Vec<PathBuf>) -> Self {
        self.sync_sources = sources;
        self
    }

    /// Watch these project directories (not recursively) for `rovue.yaml`
    /// edits in a workspace.
    pub fn with_config_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.config_dirs = dirs;
        self
    }

    /// Mark this server as the short-lived one a forced transfer starts.
    pub fn with_headless(mut self, headless: bool) -> Self {
        self.headless = headless;
        self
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
                self.config.mode,
                self.watch_dir.display()
            );
        }

        let clients: Arc<ClientRegistry> = Arc::new(ClientRegistry::new());
        let test_clients: Arc<ClientRegistry> = Arc::new(ClientRegistry::new());
        let active_studio: Arc<StdMutex<Option<ActiveStudio>>> = Arc::new(StdMutex::new(None));
        let studio_hello: Arc<Mutex<Option<SyncPayload>>> = Arc::new(Mutex::new(None));
        let pending_disk_sync: Arc<Mutex<Vec<Tx>>> = Arc::new(Mutex::new(Vec::new()));
        // A forced push needs the current Studio tree to know what to remove,
        // exactly as a forced pull needs it to know what to write. Waiters are
        // answered when the snapshot Studio was asked for arrives, never from a
        // snapshot taken earlier: serving a stale one deleted the instances the
        // project had created since.
        let pending_studio_sync: Arc<Mutex<Vec<Tx>>> = Arc::new(Mutex::new(Vec::new()));
        let config_state = Arc::new(Mutex::new(self.config.clone()));
        let sync_engine = SyncEngine::new();

        let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let (file_tx, mut file_rx) = mpsc::channel::<FileChangeEvent>(FILE_EVENT_CHANNEL_CAPACITY);
        // `root:` is normally relative (`src`) while `current_dir` is absolute,
        // so compare absolute to absolute. Otherwise the `starts_with` check
        // below never matched and `src` ended up watched twice (once on its own,
        // once through the recursive project-root watch), which delivered two
        // identical payloads to Studio for every single disk edit.
        let watch_absolute = if self.watch_dir.is_absolute() {
            self.watch_dir.clone()
        } else {
            current_dir.join(&self.watch_dir)
        };
        // Watch the sync directory recursively. When it lives inside the project
        // root, watch the root only non-recursively so `rovue.yaml` edits are
        // seen without the backend emitting duplicate events for every synced
        // file (which previously produced double Disk -> Studio updates).
        let watch_targets: Vec<(PathBuf, RecursiveMode)> = if !self.sync_sources.is_empty() {
            workspace_watch_targets(
                &self.sync_sources,
                self.workspace_root.as_deref().unwrap_or(&current_dir),
                &self.config_dirs,
            )
        } else if watch_absolute == current_dir {
            vec![(current_dir.clone(), RecursiveMode::Recursive)]
        } else if watch_absolute.starts_with(&current_dir) {
            vec![
                (watch_absolute.clone(), RecursiveMode::Recursive),
                (current_dir.clone(), RecursiveMode::NonRecursive),
            ]
        } else {
            vec![
                (watch_absolute.clone(), RecursiveMode::Recursive),
                (current_dir.clone(), RecursiveMode::Recursive),
            ]
        };
        let _watcher =
            CoreWatcher::start_watching(&watch_targets, &self.config.watch, &current_dir, file_tx)?;

        // The project root names the project in the handshake (`rovue.yaml` may
        // omit `name:`), so resolve it once for the whole server. Captures are
        // not project artifacts: they live in the machine store instead.
        let project_dir = self
            .workspace_root
            .clone()
            .or_else(|| crate::defaults::find_project_root(&watch_absolute))
            .unwrap_or_else(|| current_dir.clone());

        let clients_clone = Arc::clone(&clients);
        let test_clients_clone = Arc::clone(&test_clients);
        let config_state_clone = Arc::clone(&config_state);
        let sync_engine_clone = sync_engine.clone();
        let watch_dir_clone = self.watch_dir.clone();
        let base_dir_clone = current_dir.clone();
        let workspace_root = self.workspace_root.clone();
        let verbose_mode = self.verbose;
        // Last change broadcast for each file plus the content fingerprint it
        // was built from, used to collapse the duplicate notifications the
        // platform emits for one write. Re-sending the same change is a no-op
        // for Studio, so a file is only forwarded when its content actually
        // changed (a file edited back to an earlier value still syncs).
        let mut last_payloads: HashMap<PathBuf, (String, Option<u64>, Instant)> = HashMap::new();

        tokio::spawn(async move {
            while let Some(event) = file_rx.recv().await {
                let (path, is_removed) = match &event {
                    FileChangeEvent::Created(p) | FileChangeEvent::Modified(p) => (p, false),
                    FileChangeEvent::Removed(p) => (p, true),
                    FileChangeEvent::Renamed(from, _) => (from, false),
                };

                if let FileChangeEvent::Renamed(from, to) = &event {
                    forward_disk_rename(
                        from,
                        to,
                        &sync_engine_clone,
                        &watch_dir_clone,
                        &config_state_clone.lock().await.clone(),
                        &clients_clone,
                        &mut last_payloads,
                        verbose_mode,
                    )
                    .await;
                    continue;
                }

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
                    // A workspace reloads every descendant project and merges
                    // again, so adding or editing one of them applies live.
                    let reloaded = match &workspace_root {
                        Some(root) => crate::config::load_workspace_config(root),
                        None => RovueConfig::load_from_dir(&base_dir_clone),
                    };
                    if let Err(error) = &reloaded {
                        warn!("Keeping the previous configuration: {error}");
                    }
                    if let Ok(mut new_config) = reloaded {
                        if let Some(mode) = self.mode_override {
                            new_config.mode = mode;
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
                                "name": new_config
                                    .project_name(workspace_root.as_deref().unwrap_or(&base_dir_clone)),
                                "version": new_config.version,
                                "placeId": new_config.place_id,
                                "syncMode": new_config.mode,
                                "priority": new_config.priority,
                                "syncRoots": new_config.sync_roots,
                                "verbose": verbose_mode,
                                "reconcile": reconcile_enabled(&new_config, self.reconcile),
                                "sync": new_config.effective_tree_rules(),
                                "reflectionProperties": ReflectionEngine::serializable_properties_map(),
                                "protectedProperties": ReflectionEngine::protected_properties_map()
                            }),
                        );

                        // Saving the file with an editor fires several
                        // notifications in a row; only one handshake is
                        // useful, so the activity log does not fill up with
                        // identical "Connected" lines.
                        if should_forward_change(
                            &mut last_payloads,
                            path,
                            change_key(&handshake_payload),
                        ) {
                            broadcast_paced(&clients_clone, &handshake_payload).await;
                        }
                    }
                    continue;
                }

                let current_config = config_state_clone.lock().await.clone();
                if matches!(current_config.mode, SyncMode::ToDisk | SyncMode::Manual) {
                    continue;
                }

                // Only `rovue.yaml` lives outside the sync directory (it is seen
                // through the non-recursive project-root watch). Anything else
                // has to be inside it, otherwise the path has no Roblox
                // counterpart and mapping it broadcasts a raw absolute path such
                // as `game/C:/Users/.../src/Workspace`, which Studio answers with
                // a flood of failed `Instance.new` calls.
                if !SyncEngine::path_is_inside_watch_dir(path, &watch_dir_clone) {
                    if verbose_mode {
                        println!(
                            "{} Ignoring change outside {}: {}",
                            "[watch]".yellow().bold(),
                            watch_dir_clone.display(),
                            path.display().to_string().dimmed()
                        );
                    }
                    continue;
                }

                // Packed models are one opaque file. The ordinary file mapper
                // would invent a `pack` instance from it, and the instances the
                // file actually holds would stay invisible to Studio. Push the
                // decoded tree instead; our own writes are locked and skipped.
                if crate::model_file::is_packed_file(path) {
                    if !is_removed {
                        if let Some(directory) = path.parent() {
                            broadcast_model_to_studio(
                                directory,
                                &sync_engine_clone,
                                &watch_dir_clone,
                                &current_config,
                                &clients_clone,
                                &mut last_payloads,
                                verbose_mode,
                            )
                            .await;
                        }
                    }
                    continue;
                }

                // Content beside a pack is not an instance: the file owns the
                // whole folder. `rovue pack` writes the file and then deletes
                // `meta.yaml`, scripts and subdirectories, and forwarding those
                // removals would delete the instance in Studio even though the
                // pack still holds it. Same for `unpack`, which recreates them
                // before deleting the file.
                let inside_model = path.parent().is_some_and(|parent| {
                    crate::model_file::find_ancestor(&watch_dir_clone, parent).is_some()
                });
                if inside_model {
                    if verbose_mode {
                        println!(
                            "{} Ignoring {} inside a packed model",
                            "[watch]".yellow().bold(),
                            path.display().to_string().dimmed()
                        );
                    }
                    continue;
                }

                // A brand-new directory is a whole instance subtree: a folder
                // moved in from outside the project, or a rename whose pair the
                // platform did not report. Its files are pushed parent-first, so
                // a child never arrives before the parent that holds it.
                if !is_removed && path.is_dir() {
                    broadcast_directory_to_studio(
                        path,
                        &sync_engine_clone,
                        &watch_dir_clone,
                        &current_config,
                        &clients_clone,
                        &mut last_payloads,
                        verbose_mode,
                    )
                    .await;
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
                    // Files inside the watch directory can still be outside every
                    // sync rule (leftovers from an older, unscoped pull).
                    // Broadcasting them would recreate that stray tree in Studio.
                    if let Some(target) = payload.data.get("path").and_then(|value| value.as_str())
                    {
                        if !crate::diff::path_is_in_sync_scope(target, &current_config)
                            || !crate::diff::allows_disk_to_studio(target, &current_config)
                        {
                            if verbose_mode {
                                println!(
                                    "{} Ignoring {} outside the project's sync rules",
                                    "[watch]".yellow().bold(),
                                    target.dimmed()
                                );
                            }
                            continue;
                        }
                    }

                    if !should_forward_change(&mut last_payloads, path, change_key(&payload)) {
                        continue;
                    }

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

                    broadcast_paced(&clients_clone, &payload).await;

                    broadcast_test_trace(&test_clients_clone, "DISK_TO_STUDIO", &payload).await;
                }
            }
        });

        loop {
            // A transient accept error — EMFILE, ECONNABORTED, a peer that
            // vanished mid-handshake — must not end the loop: the listener is
            // still bound and the next connection would otherwise have no one
            // to accept it. Log, back off briefly so a persistent error cannot
            // spin the CPU, and keep serving.
            let (stream, _address) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(error) => {
                    warn!("Accept failed: {}", error);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };
            let clients_ref = Arc::clone(&clients);
            let test_clients_ref = Arc::clone(&test_clients);
            let active_studio_ref = Arc::clone(&active_studio);
            let studio_hello_ref = Arc::clone(&studio_hello);
            let pending_disk_sync_ref = Arc::clone(&pending_disk_sync);
            let pending_studio_sync_ref = Arc::clone(&pending_studio_sync);
            let sync_ref = sync_engine.clone();
            let config_state_ref = Arc::clone(&config_state);
            let watch_dir_ref = self.watch_dir.clone();
            let project_dir_ref = project_dir.clone();
            let sync_sources_ref = self.sync_sources.clone();
            let verbose = self.verbose;
            let reconcile = self.reconcile;
            let headless = self.headless;

            tokio::spawn(async move {
                if let Err(e) = handle_connection(
                    stream,
                    clients_ref,
                    test_clients_ref,
                    active_studio_ref,
                    studio_hello_ref,
                    pending_disk_sync_ref,
                    pending_studio_sync_ref,
                    sync_ref,
                    config_state_ref,
                    watch_dir_ref,
                    project_dir_ref,
                    sync_sources_ref,
                    verbose,
                    reconcile,
                    headless,
                )
                .await
                {
                    if verbose && !is_health_probe(&e) {
                        warn!("Connection error: {}", e);
                    }
                }
            });
        }
    }
}

/// The place a pinned server refuses, if the client is somewhere else.
///
/// `place_id: 0` means "serve any place", which is the historical behaviour and
/// keeps existing projects working. A plugin too old to report `placeId` is let
/// through: refusing on a missing field would make an upgrade mandatory.
fn refused_place(expected: u64, hello: &Value) -> Option<u64> {
    if expected == 0 {
        return None;
    }
    let reported = hello.get("placeId").and_then(Value::as_u64)?;
    (reported != expected).then_some(reported)
}

/// A client that opens a connection and closes it before the WebSocket
/// handshake completes is a health probe, not a client that failed: the editor
/// polls the port that way to know whether the server is up, every couple of
/// seconds. Reporting it as an error fills the log with noise and buries the
/// events that matter.
fn is_health_probe(error: &RovueError) -> bool {
    error.to_string().contains("Handshake not finished")
}

/// Reconcile (the Studio diff modal) is only meaningful when the project asks
/// for it. `priority: disk|studio` resolves conflicts automatically, and forced
/// CLI syncs disable it entirely.
fn reconcile_enabled(config: &RovueConfig, server_allows_reconcile: bool) -> bool {
    server_allows_reconcile
        && config.reconcile
        && config.priority == PriorityOption::Ask
        && config.mode == SyncMode::Bidirectional
}

/// What a freshly connected Studio session should do before the user asks for
/// anything.
///
/// This is deliberately *not* "push the disk tree on every handshake". A
/// connection is not a conflict resolution: with `priority: ask` the diff modal
/// decides, and with `toDisk`, `manual` or `priority: studio` the disk is not
/// the side that wins. Pushing first wrote the disk over Studio and then asked
/// about a tree that no longer existed, so instances the push had just created
/// showed up as "only on disk" in the very modal that was supposed to decide
/// their fate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectSync {
    /// Nobody acts until the modal or an explicit `push`/`pull` says so.
    None,
    /// The disk is authoritative: send its tree to Studio.
    PushDisk,
    /// Studio is authoritative: ask for a snapshot and write it to disk.
    PullStudio,
}

fn connect_sync(
    config: &RovueConfig,
    server_allows_reconcile: bool,
    headless: bool,
) -> ConnectSync {
    // A forced run starts an ephemeral server (`push`, `pull`, `sync`) and
    // drives the transfer itself. Acting on connect would race that decision —
    // a connect push during `pull` would recreate on Studio what the pull is
    // about to delete on disk.
    if headless {
        return ConnectSync::None;
    }
    match config.mode {
        SyncMode::ToStudio => ConnectSync::PushDisk,
        SyncMode::ToDisk => ConnectSync::PullStudio,
        SyncMode::Manual => ConnectSync::None,
        SyncMode::Bidirectional => match config.priority {
            PriorityOption::Disk => ConnectSync::PushDisk,
            PriorityOption::Studio => ConnectSync::PullStudio,
            // The modal answers `ask`. When it cannot open (`reconcile: false`
            // or `--no-reconcile`) nobody can answer, and the disk is the
            // working copy, which is the documented default.
            PriorityOption::Ask => {
                if reconcile_enabled(config, server_allows_reconcile) {
                    ConnectSync::None
                } else {
                    ConnectSync::PushDisk
                }
            }
        },
    }
}

/// Describe a disk instance that will not be pushed to Studio.
///
/// A path with no Roblox counterpart is the case worth naming: the Roblox side
/// is empty or a stray path, so the disk path is what tells the user which
/// directory or file is being skipped, and why it cannot be synced.
fn unpushed_note(disk_path: &Path, roblox_path: &str) -> String {
    if SyncEngine::is_valid_roblox_path(roblox_path) {
        roblox_path.to_string()
    } else {
        format!("{} (no Roblox counterpart)", disk_path.display())
    }
}

/// Parse the disk side of the sync: the declared sources of a merged
/// workspace, or the single watch directory of a normal project.
fn parse_disk_tree(
    watch_dir: &Path,
    sync_sources: &[PathBuf],
    config: &RovueConfig,
    project_root: &Path,
) -> Result<crate::dom::RovueDom> {
    if sync_sources.is_empty() {
        ProjectParser::parse_directory_with(watch_dir, Some(config), Some(project_root))
    } else {
        ProjectParser::parse_sync_sources_with(sync_sources, Some(config), Some(project_root))
    }
}

/// Watch what is actually synced in a workspace: each source tree, plus the
/// project directories that hold a `rovue.yaml` (so edits reload the merge).
///
/// The workspace root itself is not watched recursively: `.git`, docs and
/// generated files exist there but are not part of any project.
fn workspace_watch_targets(
    sources: &[PathBuf],
    workspace_root: &Path,
    config_dirs: &[PathBuf],
) -> Vec<(PathBuf, RecursiveMode)> {
    let mut targets: Vec<(PathBuf, RecursiveMode)> = Vec::new();
    let mut nested: Vec<PathBuf> = Vec::new();

    // Outer sources first: a source that already sits inside a watched one
    // would otherwise deliver every event twice.
    let mut sorted_sources = sources.to_vec();
    sorted_sources.sort_by_key(|path| path.components().count());
    for source in sorted_sources {
        if nested.iter().any(|watched| source.starts_with(watched)) {
            continue;
        }
        targets.push((source.clone(), RecursiveMode::Recursive));
        nested.push(source);
    }

    if !targets
        .iter()
        .any(|(path, _)| path.as_path() == workspace_root)
    {
        targets.push((workspace_root.to_path_buf(), RecursiveMode::NonRecursive));
    }
    for dir in config_dirs {
        if nested.iter().any(|watched| dir.starts_with(watched)) {
            continue;
        }
        if !targets.iter().any(|(path, _)| path == dir) {
            targets.push((dir.clone(), RecursiveMode::NonRecursive));
        }
    }

    targets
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
    clients: Arc<ClientRegistry>,
    test_clients: Arc<ClientRegistry>,
    active_studio: Arc<StdMutex<Option<ActiveStudio>>>,
    studio_hello: Arc<Mutex<Option<SyncPayload>>>,
    pending_disk_sync: Arc<Mutex<Vec<Tx>>>,
    pending_studio_sync: Arc<Mutex<Vec<Tx>>>,
    sync_engine: SyncEngine,
    config_state: Arc<Mutex<RovueConfig>>,
    watch_dir: PathBuf,
    project_dir: PathBuf,
    sync_sources: Vec<PathBuf>,
    verbose: bool,
    reconcile: bool,
    headless: bool,
) -> Result<()> {
    let config = config_state.lock().await.clone();
    // Projects without a `name:` in `rovue.yaml` are known by their folder.
    let project_name = config.project_name(&project_dir);
    let ws_stream = accept_async(stream)
        .await
        .map_err(|e| RovueError::Generic(e.to_string()))?;

    let (mut ws_sender, mut ws_receiver) = ws_stream.split();
    let (tx, mut rx) = mpsc::channel::<Message>(CLIENT_CHANNEL_CAPACITY);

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
            "syncMode": config.mode,
            "priority": config.priority,
            "syncRoots": config.sync_roots,
            "verbose": verbose,
            "reconcile": reconcile_enabled(&config, reconcile),
            "sync": config.effective_tree_rules(),
            "reflectionProperties": ReflectionEngine::serializable_properties_map(),
            "protectedProperties": ReflectionEngine::protected_properties_map()
        }),
    );

    if let Ok(json_str) = serde_json::to_string(&handshake_payload) {
        let _ = ws_sender.send(Message::Text(json_str)).await;
    }

    // A connection makes the sync decision only once, and only when the
    // project says disk is authoritative. `priority: ask` waits for the diff
    // modal, `priority: studio`/`toDisk` asks Studio for its tree instead, and
    // `manual` waits for an explicit transfer.
    match connect_sync(&config, reconcile, headless) {
        ConnectSync::None => {}
        ConnectSync::PullStudio => {
            // The plugin does not volunteer a snapshot when reconciliation is
            // off, so the server asks for the tree it is about to trust. The
            // snapshot handler writes it to disk.
            let request = SyncPayload::new(
                SyncAction::RequestSnapshot,
                json!({
                    "sync": config.effective_tree_rules(),
                    "syncRoots": config.sync_roots,
                    "reason": "connect-priority-studio"
                }),
            );
            if let Ok(json_str) = serde_json::to_string(&request) {
                let _ = ws_sender.send(Message::Text(json_str)).await;
            }
        }
        ConnectSync::PushDisk => {
            // Initial sync: send parents before children. `RovueDom` stores nodes
            // in a HashMap, so iterating over values directly could create a
            // descendant before its parent. The plugin would then create the
            // missing parent as a Folder and keep that class forever (for
            // example, a Part fixture would become an unusable Folder). Keep the
            // initial tree deterministic.
            if let Ok(parsed_dom) =
                parse_disk_tree(&watch_dir, &sync_sources, &config, &project_dir)
            {
                let mut node_paths: Vec<PathBuf> = parsed_dom.nodes.keys().cloned().collect();
                sort_node_paths_parent_first(&mut node_paths);

                let mut outside_scope: Vec<String> = Vec::new();

                for node_path in node_paths {
                    let Some(node) = parsed_dom.nodes.get(&node_path) else {
                        continue;
                    };
                    let roblox_path =
                        SyncEngine::map_path_to_roblox(&node.path, &watch_dir, &config);

                    // A directory inside the watch directory can still be outside
                    // every sync rule (leftovers from an older, unscoped pull).
                    // Pushing it would create that stray tree in Studio as bogus
                    // instances that a plugin cannot even construct.
                    let normalized_roblox_path = crate::diff::normalize_roblox_path(&roblox_path);
                    if crate::diff::is_ignored_roblox_path(&normalized_roblox_path)
                        || !crate::diff::path_is_in_sync_scope(&roblox_path, &config)
                        || !crate::diff::allows_disk_to_studio(&roblox_path, &config)
                    {
                        outside_scope.push(unpushed_note(&node.path, &roblox_path));
                        continue;
                    }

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

                SyncEngine::report_skipped_paths("disk", &outside_scope);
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

    // The forward task owns the sink. It exits as soon as the socket write
    // fails (a dead peer) and aborts nothing else, so a disconnecting client is
    // noticed promptly instead of leaking a task parked on `rx.recv()`.
    //
    // A periodic ping is a cheap liveness probe: a half-open TCP connection
    // (Studio closed abruptly) produces no read error, so without a write the
    // task would linger until the OS gave up.
    let forward = tokio::spawn(async move {
        let mut ping = tokio::time::interval(CLIENT_PING_INTERVAL);
        // `interval` fires its first tick immediately; consume it so the first
        // probe is genuinely one interval away.
        ping.tick().await;
        loop {
            tokio::select! {
                biased;
                maybe = rx.recv() => match maybe {
                    Some(message) => {
                        if ws_sender.send(message).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                },
                _ = ping.tick() => {
                    if ws_sender.send(Message::Ping(Vec::new())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    // Register only now, after the direct initial-tree push has drained over the
    // socket: registering earlier would let broadcasts queue against a forward
    // task that is not running yet, and a large initial tree could then trip the
    // bounded queue and evict a client that was in fact healthy.
    let client_id = ClientId::next();
    let abort = forward.abort_handle();
    clients.insert(client_id, tx.clone(), abort.clone());
    // Drop (not abort) the JoinHandle: the task is detached and lives until its
    // socket dies or the guard/registry aborts it.
    drop(forward);
    // RAII removal: however this handler returns — early `?`, a panic, or the
    // normal end of the receive loop — the registry entries and the forward
    // task go away with it.
    let _registration = ClientGuard {
        id: client_id,
        clients: Arc::clone(&clients),
        test_clients: Arc::clone(&test_clients),
        active_studio: Arc::clone(&active_studio),
    };

    let watch_dir_clone = watch_dir.clone();
    let project_dir_clone = project_dir.clone();
    let mut studio_transaction_id = None;
    // One Studio answers the capture request, and only its final chunk writes the
    // file: a half-written `defaults.json` would be worse than none at all.
    let mut defaults_capture: Option<(crate::defaults::DefaultRegistry, u64)> = None;
    let mut snapshot_assembly: Option<SnapshotAssembly> = None;
    let mut registered_as_test_client = false;
    // The engine version the connected Studio reported, kept so a reconnect (or
    // a repeated hello) can be compared against the capture without re-parsing.
    let mut studio_engine_version: Option<String> = None;
    // The version comparison asks for a fresh capture at most once per session
    // for the same mismatch; a second hello must not re-probe hundreds of
    // classes.
    let mut capture_re_requested = false;
    // A plugin that reports no parseable version must not lose the project's
    // defaults; say so once instead of on every payload.
    let mut version_warning_emitted = false;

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
                let sync_mode = current_config.mode;
                let config_clone = current_config;

                if payload.source == "TEST_RUNNER" && !registered_as_test_client {
                    // Same session, same queue: register the identical sender
                    // and abort handle under the same id so the RAII guard can
                    // remove both registries with one lookup.
                    test_clients.insert(client_id, tx.clone(), abort.clone());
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

                // A capture describes the engine, not the file tree, so it has to
                // work in every sync mode and must never reach the disk writer.
                // What it produces is the file that lets later runs — Studio
                // closed — answer with real defaults instead of "unknown".
                if payload.action == SyncAction::DefaultsCapture {
                    let engine_version = payload
                        .data
                        .get("engineVersion")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown");
                    // The capture is the engine's own answer. If the hello
                    // already named a generation, surface a disagreement instead
                    // of recording a different build's defaults unremarked.
                    if let Some(hello_version) = studio_engine_version.as_deref() {
                        if crate::defaults::generation_component(hello_version)
                            != crate::defaults::generation_component(engine_version)
                        {
                            warn!(
                                "Capture reports engine {} but Studio's hello reported {}",
                                engine_version, hello_version
                            );
                        }
                    }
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

                    let chunk = crate::defaults::DefaultRegistry::from_json(&json!({
                        "studioVersion": engine_version,
                        "source": "rovue-plugin",
                        "classes": payload
                            .data
                            .get("classes")
                            .cloned()
                            .unwrap_or_else(|| json!({})),
                    }));

                    if chunk_index <= 1 || defaults_capture.is_none() {
                        defaults_capture = Some((chunk, total_chunks));
                    } else if let Some((accumulated, _)) = defaults_capture.as_mut() {
                        accumulated.merge_from(&chunk);
                    }

                    if chunk_index < total_chunks {
                        continue;
                    }

                    let Some((registry, _)) = defaults_capture.take() else {
                        continue;
                    };
                    if registry.is_empty() {
                        // Never write an empty capture: a capture file existing
                        // and knowing nothing is worse than it not existing.
                        println!(
                            "{} Studio captured no default at all; nothing was written.",
                            "·".yellow().bold()
                        );
                        continue;
                    }

                    let Some(path) = crate::defaults::capture_path() else {
                        eprintln!(
                            "{} Could not store the capture: no cache directory is available; \
                             set ROVUE_DEFAULTS to a file path.",
                            "✗".red().bold()
                        );
                        continue;
                    };
                    match registry.save(&path) {
                        Ok(()) => {
                            println!(
                                "{} Captured {} default(s) across {} class(es) into {} (engine {})",
                                "✓".green().bold(),
                                registry.property_count(),
                                registry.class_count(),
                                path.display(),
                                registry.studio_version().unwrap_or("unknown")
                            );
                            // The answer came from the Studio that is connected
                            // right now, so it is this engine's word even if the
                            // machine held nothing (or something stale) before:
                            // hot-swap it in and trust it immediately rather than
                            // waiting for a restart.
                            crate::defaults::install(registry, Some(path));
                        }
                        Err(error) => eprintln!(
                            "{} Could not write {}: {}",
                            "✗".red().bold(),
                            path.display(),
                            error
                        ),
                    }
                    continue;
                }

                if payload.action == SyncAction::StudioSnapshot {
                    let snapshot_id = payload
                        .data
                        .get("snapshotId")
                        .or_else(|| payload.data.get("snapshotID"))
                        .or_else(|| payload.data.get("snapshot_id"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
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

                    // Single-flight per connection: accumulate locally, only acting
                    // once every chunk has arrived. On error/disconnect the partial
                    // state below is simply dropped.
                    if snapshot_assembly.is_none() {
                        snapshot_assembly = Some(SnapshotAssembly::new());
                    }
                    if let Some(assembly) = snapshot_assembly.as_mut() {
                        if let Err(e) =
                            assembly.push(snapshot_id, chunk_index, total_chunks, instances)
                        {
                            warn!("Studio snapshot chunk rejected: {}", e);
                            // Cap exceeded: drop the partial state rather than
                            // letting it grow forever.
                            snapshot_assembly = None;
                            continue;
                        }
                    }

                    let mut assembly_is_complete = false;
                    if let Some(assembly) = snapshot_assembly.as_ref() {
                        assembly_is_complete = assembly.is_complete();
                    }
                    if !assembly_is_complete {
                        continue;
                    }

                    let complete_instances = match snapshot_assembly.as_mut() {
                        Some(assembly) => assembly.finish().unwrap_or_default(),
                        None => Vec::new(),
                    };
                    snapshot_assembly = None;

                    // A snapshot arrived: apply it to disk ONCE and answer EVERY
                    // client that has been waiting for a disk overwrite. The queue
                    // is shared across connections (the CLI asks, Studio answers),
                    // so drain it all here rather than serving a single slot.
                    let waiters = {
                        let mut guard = pending_disk_sync.lock().await;
                        std::mem::take(&mut *guard)
                    };
                    if !waiters.is_empty() {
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
                            for requester_tx in &waiters {
                                reply(requester_tx, Message::Text(json_str.clone()));
                            }
                        }
                        continue;
                    }

                    // A forced push was waiting for the tree it must mirror.
                    // The snapshot just arrived, so extras can be removed and
                    // every disk node written in one pass.
                    let studio_waiters = {
                        let mut guard = pending_studio_sync.lock().await;
                        std::mem::take(&mut *guard)
                    };
                    if !studio_waiters.is_empty() {
                        println!(
                            "{} Applying disk project to Roblox Studio (mirror of {} Studio instance(s))...",
                            "[sync:studio]".blue().bold(),
                            complete_instances.len()
                        );
                        let ack = match overwrite_studio_from_disk(
                            &clients,
                            &watch_dir_clone,
                            &config_clone,
                            &project_dir,
                            Some(&complete_instances),
                            &sync_sources,
                        )
                        .await
                        {
                            Ok(ack) => ack,
                            Err(error) => SyncPayload::new(
                                SyncAction::Ack,
                                json!({
                                    "status": "error",
                                    "action": "FORCE_OVERWRITE_STUDIO",
                                    "error": error.to_string()
                                }),
                            ),
                        };
                        if let Ok(json_str) = serde_json::to_string(&ack) {
                            for requester_tx in &studio_waiters {
                                reply(requester_tx, Message::Text(json_str.clone()));
                            }
                        }
                        continue;
                    }

                    // Forced CLI syncs and an automatic conflict policy must
                    // not open Studio's reconciliation modal. Resolve here with
                    // the same rule the connection itself used, so `toDisk` and
                    // `priority: studio` pull rather than push.
                    if !reconcile_enabled(&config_clone, reconcile) {
                        let ack = match connect_sync(&config_clone, reconcile, headless) {
                            ConnectSync::PushDisk => {
                                match overwrite_studio_from_disk(
                                    &clients,
                                    &watch_dir_clone,
                                    &config_clone,
                                    &project_dir,
                                    Some(&complete_instances),
                                    &sync_sources,
                                )
                                .await
                                {
                                    Ok(ack) => ack,
                                    Err(error) => {
                                        // A failed overwrite must not tear down
                                        // the session: report it to this client
                                        // and keep the connection alive.
                                        warn!("Failed to update Roblox Studio: {}", error);
                                        SyncPayload::new(
                                            SyncAction::Ack,
                                            json!({
                                                "status": "error",
                                                "action": "FORCE_OVERWRITE_STUDIO",
                                                "error": error.to_string()
                                            }),
                                        )
                                    }
                                }
                            }
                            ConnectSync::PullStudio => overwrite_disk_from_studio(
                                &complete_instances,
                                &watch_dir_clone,
                                &config_clone,
                                &sync_engine,
                            ),
                            ConnectSync::None => continue,
                        };
                        if let Ok(json_str) = serde_json::to_string(&ack) {
                            reply(&tx, Message::Text(json_str));
                        }
                        continue;
                    }

                    let parsed_dom = parse_disk_tree(
                        &watch_dir_clone,
                        &sync_sources,
                        &config_clone,
                        &project_dir_clone,
                    )
                    .unwrap_or_default();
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
                            reply(&tx, Message::Text(json_str));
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
                        // Only a snapshot the caller sent with the request is
                        // used as is (the reconciliation widget carries the one
                        // the user was looking at). Everything else — `rovue
                        // pull`, `rovue sync --direction to-disk` — asks Studio
                        // for the tree as it is now. Replaying an earlier one is
                        // what deleted every instance created since it was taken.
                        let provided = payload
                            .data
                            .get("instances")
                            .and_then(|instances_val| {
                                serde_json::from_value::<Vec<crate::diff::StudioInstanceSnapshot>>(
                                    instances_val.clone(),
                                )
                                .ok()
                            })
                            .filter(|list| !list.is_empty());

                        if let Some(ref inst_list) = provided {
                            let ack = overwrite_disk_from_studio(
                                inst_list,
                                &watch_dir_clone,
                                &config_clone,
                                &sync_engine,
                            );
                            if let Ok(json_str) = serde_json::to_string(&ack) {
                                reply(&tx, Message::Text(json_str));
                            }
                        } else {
                            // Request a snapshot of Studio as it is now.
                            pending_disk_sync.lock().await.push(tx.clone());
                            let req = SyncPayload::new(
                                SyncAction::RequestSnapshot,
                                json!({
                                    "sync": config_clone.effective_tree_rules(),
                                    "syncRoots": config_clone.sync_roots
                                }),
                            );
                            broadcast_payload(&clients, &req).await;
                        }
                    } else if choice == "KEEP_DISK" {
                        // A mirror needs Studio's current tree to know what the
                        // project no longer contains. Apply the disk first so
                        // the answer is not delayed by the round-trip, then ask
                        // for the tree and delete what is left over.
                        pending_studio_sync.lock().await.push(tx.clone());
                        let req = SyncPayload::new(
                            SyncAction::RequestSnapshot,
                            json!({
                                "sync": config_clone.effective_tree_rules(),
                                "syncRoots": config_clone.sync_roots,
                                "reason": "forced-push"
                            }),
                        );
                        broadcast_payload(&clients, &req).await;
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
                        // A plugin that names its version enters the single-Studio
                        // arbitration. Older plugins omit it and keep the legacy
                        // behaviour, so an upgrade never evicts a session that
                        // cannot understand the notice.
                        if let Some(plugin_version) =
                            payload.data.get("pluginVersion").and_then(Value::as_str)
                        {
                            let claim =
                                claim_studio_session(&active_studio, client_id, plugin_version);
                            if let Some(active_version) = claim.active_version {
                                let notice = SyncPayload::new(
                                    SyncAction::StudioSuperseded,
                                    json!({
                                        "reason": "another Rovue plugin owns this server",
                                        "pluginVersion": plugin_version,
                                        "activeVersion": active_version,
                                        "won": claim.won,
                                    }),
                                );
                                let text = serde_json::to_string(&notice).ok();
                                if claim.won {
                                    // The displaced session is about to be closed; let
                                    // it read the notice before its forward task stops.
                                    if let (Some(previous), Some(text)) =
                                        (claim.previous_client_id, text)
                                    {
                                        clients.send_to(previous, Message::Text(text));
                                        tokio::time::sleep(Duration::from_millis(150)).await;
                                        clients.remove(previous);
                                    }
                                } else {
                                    if let Some(text) = text {
                                        let _ = tx.send(Message::Text(text)).await;
                                    }
                                    tokio::time::sleep(Duration::from_millis(150)).await;
                                    // This connection must not read or write sync state:
                                    // the registered plugin is the only authority.
                                    return Ok(());
                                }
                            }
                        }

                        // Rojo calls this `servePlaceIds`. A server pinned to a
                        // place refuses a Studio session opened elsewhere
                        // instead of pushing the project into the wrong place.
                        if let Some(refused) = refused_place(config_clone.place_id, &payload.data) {
                            let notice = SyncPayload::new(
                                SyncAction::StudioSuperseded,
                                json!({
                                    "reason": format!(
                                        "this server serves place {}; Studio is on {}. Open the right place or change `place_id:`",
                                        config_clone.place_id, refused
                                    ),
                                    "expectedPlaceId": config_clone.place_id,
                                    "placeId": refused,
                                    "won": false,
                                }),
                            );
                            if let Ok(text) = serde_json::to_string(&notice) {
                                let _ = tx.send(Message::Text(text)).await;
                            }
                            tokio::time::sleep(Duration::from_millis(150)).await;
                            return Ok(());
                        }

                        studio_transaction_id = Some(payload.transaction_id.clone());
                        studio_engine_version = payload
                            .data
                            .get("engineVersion")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        *studio_hello.lock().await = Some(payload.clone());

                        // A capture belongs to one engine generation. Compare it
                        // with the engine that just said hello: only a matching
                        // (or unknown) engine may trust it enough to omit values.
                        let capture_version = crate::defaults::active()
                            .and_then(|registry| registry.studio_version());
                        let trust = crate::defaults::capture_trust(
                            studio_engine_version.as_deref(),
                            capture_version,
                        );
                        let mut version_mismatch = false;
                        match trust {
                            crate::defaults::CaptureTrust::Trusted => {
                                crate::defaults::set_trusted(true);
                            }
                            crate::defaults::CaptureTrust::Untrusted => {
                                crate::defaults::set_trusted(false);
                                version_mismatch = true;
                            }
                            crate::defaults::CaptureTrust::NoCapture => {}
                        }
                        if capture_version.is_some()
                            && studio_engine_version
                                .as_deref()
                                .and_then(crate::defaults::generation_component)
                                .is_none()
                            && !version_warning_emitted
                        {
                            // Documented choice: an engine that reports no
                            // parseable version (an older plugin) keeps the
                            // project's capture trusted rather than losing it.
                            warn!(
                                "Studio reported no parseable engine version; keeping the existing default capture trusted"
                            );
                            version_warning_emitted = true;
                        }

                        // Without a capture every unwritten default stays unknown
                        // forever, so ask the only process that can see a real
                        // engine. The handshake left on connect, which means the
                        // plugin holds its reflection property map before it reads
                        // this request. A version mismatch asks again once per
                        // session, because the answer on disk is not this
                        // engine's.
                        let missing_capture = defaults_capture.is_none()
                            && !crate::defaults::session_has_capture(&project_dir);
                        let re_request = version_mismatch && !capture_re_requested;
                        if missing_capture || re_request {
                            let request = SyncPayload::new(
                                SyncAction::DefaultsRequest,
                                json!({
                                    "classes": ReflectionEngine::get_creatable_classes()
                                        .unwrap_or_default(),
                                    "reason": if re_request {
                                        "version-mismatch"
                                    } else {
                                        "missing-capture"
                                    }
                                }),
                            );
                            if let Ok(json_str) = serde_json::to_string(&request) {
                                reply(&tx, Message::Text(json_str));
                            }
                            if re_request {
                                capture_re_requested = true;
                            }
                        }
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
                // A payload the disk writer cannot apply is the peer's problem,
                // not a reason to drop a working connection and every sync in
                // flight. Report it to this client only and keep reading.
                let failed_action = payload.action.clone();
                if let Err(error) = handle_incoming_payload(
                    payload,
                    &sync_engine,
                    &watch_dir_clone,
                    &config_clone,
                    verbose,
                ) {
                    warn!("Failed to apply inbound payload: {}", error);
                    let ack = SyncPayload::new(
                        SyncAction::Ack,
                        json!({
                            "status": "error",
                            "action": format!("{:?}", failed_action),
                            "error": error.to_string(),
                        }),
                    );
                    if let Ok(json_str) = serde_json::to_string(&ack) {
                        reply(&tx, Message::Text(json_str));
                    }
                }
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

async fn broadcast_test_trace(clients: &ClientRegistry, direction: &str, payload: &SyncPayload) {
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
    clients.broadcast(Message::Text(json_str));
}

/// Fan a payload out to every connected client. Retained as an `async fn` so
/// call sites read uniformly even though the fan-out itself never awaits.
async fn broadcast_payload(clients: &ClientRegistry, payload: &SyncPayload) {
    let Ok(json_str) = serde_json::to_string(payload) else {
        return;
    };
    clients.broadcast(Message::Text(json_str));
}

/// Push the entire disk project into Studio, creating or updating every
/// instance. Used by `push`, forced reconcile, and `priority: disk`.
///
/// When `studio_snapshot` carries the tree Studio held before the push, the
/// push is a mirror: instance paths the project does not contain are removed
/// first, so a force push leaves Studio describing the disk and nothing else.
/// Without a snapshot (a reconcile choice that has no tree at hand) only
/// creates and updates are sent.
async fn overwrite_studio_from_disk(
    clients: &Arc<ClientRegistry>,
    watch_dir: &Path,
    config: &RovueConfig,
    project_dir: &Path,
    studio_snapshot: Option<&[crate::diff::StudioInstanceSnapshot]>,
    sync_sources: &[PathBuf],
) -> Result<SyncPayload> {
    let parsed_dom = parse_disk_tree(watch_dir, sync_sources, config, project_dir)?;
    let mut node_paths: Vec<PathBuf> = parsed_dom.nodes.keys().cloned().collect();
    sort_node_paths_parent_first(&mut node_paths);

    let mut disk_paths: std::collections::HashSet<String> = std::collections::HashSet::new();
    for node in parsed_dom.nodes.values() {
        let path = SyncEngine::map_path_to_roblox(&node.path, watch_dir, config);
        if !path.is_empty() {
            disk_paths.insert(crate::diff::normalize_roblox_path(&path));
        }
    }

    // A rule target is a container the project mirrors, not an instance the
    // project owns: `Workspace` is never "missing from the disk".
    let rule_roots: Vec<String> = config
        .effective_tree_rules()
        .iter()
        .map(|rule| crate::diff::normalize_roblox_path(&rule.target))
        .filter(|target| !target.is_empty() && target != "game" && target != "datamodel")
        .collect();

    // Class changes are replacements, not updates: the plugin cannot change
    // `ClassName` on an existing instance, and its create path reuses one. With
    // the pre-push tree at hand, a mismatched instance is removed so the
    // create that follows builds it with the disk's class.
    let studio_classes: HashMap<String, String> = studio_snapshot
        .map(|snapshot| {
            snapshot
                .iter()
                .map(|item| {
                    (
                        crate::diff::normalize_roblox_path(&item.path),
                        item.class_name.clone(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let mut class_removals: Vec<String> = Vec::new();

    if let Some(snapshot) = studio_snapshot {
        let mut removals: Vec<String> = snapshot
            .iter()
            .map(|item| crate::diff::normalize_roblox_path(&item.path))
            .filter(|path| {
                !path.is_empty()
                    && !crate::diff::is_ignored_roblox_path(path)
                    && crate::diff::path_is_in_sync_scope(path, config)
                    && crate::diff::allows_disk_to_studio(path, config)
                    && !disk_paths.contains(path)
                    && !rule_roots.iter().any(|root| root == path)
            })
            .collect();

        // Removing a parent removes its subtree, so a child is redundant when
        // an ancestor is already going. Shallowest first decides that, then the
        // deepest is sent first so a parent never disappears while a payload
        // still names something under it.
        removals.sort_by_key(|path| path.matches('/').count());
        let mut roots: Vec<String> = Vec::new();
        for path in removals {
            if !roots
                .iter()
                .any(|root| path.starts_with(&format!("{root}/")))
            {
                roots.push(path);
            }
        }
        roots.sort_by_key(|path| std::cmp::Reverse(path.matches('/').count()));

        for path in &roots {
            let payload = SyncPayload::new(
                SyncAction::RemoveInstance,
                json!({ "path": path, "force": true }),
            );
            broadcast_paced(clients, &payload).await;
        }
        if !roots.is_empty() {
            println!(
                "{} Removed {} instance(s) that no longer exist on disk.",
                "[sync:studio]".blue().bold(),
                roots.len()
            );
        }
    }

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

    // A directory inside the watch directory can still be outside every sync
    // rule (leftovers from an older, unscoped pull). Pushing it would recreate
    // that stray tree in Studio as bogus instances, so it is skipped and
    // reported once instead.
    let mut outside_scope: Vec<String> = Vec::new();
    let mut pushed = 0usize;

    for node_path in &node_paths {
        if let Some(node) = parsed_dom.nodes.get(node_path) {
            let roblox_path = SyncEngine::map_path_to_roblox(&node.path, watch_dir, config);
            let normalized_roblox_path = crate::diff::normalize_roblox_path(&roblox_path);
            if crate::diff::is_ignored_roblox_path(&normalized_roblox_path)
                || !crate::diff::path_is_in_sync_scope(&roblox_path, config)
                || !crate::diff::allows_disk_to_studio(&roblox_path, config)
            {
                outside_scope.push(unpushed_note(&node.path, &roblox_path));
                continue;
            }

            // Direct children of the DataModel are services: the engine owns
            // their class, so a disk folder named after one never replaces it.
            if normalized_roblox_path.contains('/')
                && studio_classes
                    .get(&normalized_roblox_path)
                    .is_some_and(|studio_class| studio_class != &node.class_name)
                && !class_removals
                    .iter()
                    .any(|root| normalized_roblox_path.starts_with(&format!("{root}/")))
            {
                let payload = SyncPayload::new(
                    SyncAction::RemoveInstance,
                    json!({ "path": roblox_path, "force": true }),
                );
                broadcast_paced(clients, &payload).await;
                class_removals.push(normalized_roblox_path.clone());
            }

            pushed += 1;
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
            broadcast_paced(clients, &create_payload).await;
            if let Some(ref script_code) = node.script_content {
                let script_payload = SyncPayload::new(
                    SyncAction::UpdateScript,
                    json!({
                        "path": roblox_path,
                        "content": script_code,
                        "force": true
                    }),
                );
                broadcast_paced(clients, &script_payload).await;
            }
        }
        if let Some(ref pb) = pb {
            pb.inc(1);
        }
    }
    if let Some(pb) = pb {
        pb.finish_and_clear();
    }

    SyncEngine::report_skipped_paths("disk", &outside_scope);

    println!(
        "{} Roblox Studio successfully updated from disk.",
        "✓".green().bold()
    );
    Ok(SyncPayload::new(
        SyncAction::Ack,
        json!({
            "status": "success",
            "action": "FORCE_OVERWRITE_STUDIO",
            "nodesCount": pushed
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
            error!("Failed to apply snapshot to disk: {}", e);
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

/// Whether a disk→Studio payload names a path the project owns.
fn payload_is_in_sync_scope(payload: &SyncPayload, config: &RovueConfig) -> bool {
    let Some(target) = payload.data.get("path").and_then(|value| value.as_str()) else {
        return false;
    };
    crate::diff::path_is_in_sync_scope(target, config)
        && crate::diff::allows_disk_to_studio(target, config)
}

/// Push every instance stored inside a packed model to Studio.
///
/// A pack file is one opaque file on disk, but Studio still needs the instances
/// it holds. They are sent parent-first for the same reason as the initial sync:
/// a plugin that receives a child before its parent creates the missing parent
/// as a Folder and keeps that class forever.
#[allow(clippy::too_many_arguments)]
async fn broadcast_model_to_studio(
    directory: &Path,
    sync_engine: &SyncEngine,
    watch_dir: &Path,
    config: &RovueConfig,
    clients: &Arc<ClientRegistry>,
    seen: &mut HashMap<PathBuf, (String, Option<u64>, Instant)>,
    verbose: bool,
) {
    let Some((file, format)) = crate::model_file::find_in_dir(directory) else {
        return;
    };
    // A write this server just performed is already reflected in Studio; the
    // watcher event is an echo, and re-creating the tree would only add noise.
    if sync_engine.is_locked(&file) {
        return;
    }

    let project_root = crate::model_file::project_root_for(watch_dir, config);
    if crate::model_file::policy_for(Some(config), Some(&project_root), directory).is_none() {
        // `models: false` means the folder is not an instance at all, so it
        // must not appear in Studio either.
        return;
    }

    let packed = match crate::model_file::PackedModel::read(directory, file.clone(), format) {
        Ok(packed) => packed,
        Err(error) => {
            warn!(
                "Cannot broadcast packed model '{}': {error}",
                file.display()
            );
            return;
        }
    };

    let mut dom = crate::dom::RovueDom::new();
    crate::model_file::expand_into(&mut dom, &packed, &project_root);
    let mut node_paths: Vec<PathBuf> = dom.nodes.keys().cloned().collect();
    sort_node_paths_parent_first(&mut node_paths);

    let mut payloads = Vec::new();
    let mut outside_scope = Vec::new();
    for node_path in node_paths {
        let Some(node) = dom.nodes.get(&node_path) else {
            continue;
        };
        let roblox_path = SyncEngine::map_path_to_roblox(&node.path, watch_dir, config);
        let normalized = crate::diff::normalize_roblox_path(&roblox_path);
        if crate::diff::is_ignored_roblox_path(&normalized)
            || !crate::diff::path_is_in_sync_scope(&roblox_path, config)
            || !crate::diff::allows_disk_to_studio(&roblox_path, config)
        {
            outside_scope.push(unpushed_note(&node.path, &roblox_path));
            continue;
        }

        payloads.push(SyncPayload::new(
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
                "Tags": node.tags.clone().unwrap_or_default()
            }),
        ));
        if let Some(source) = &node.script_content {
            payloads.push(SyncPayload::new(
                SyncAction::UpdateScript,
                json!({ "path": roblox_path, "content": source }),
            ));
        }
    }
    SyncEngine::report_skipped_paths("disk", &outside_scope);

    if payloads.is_empty() {
        return;
    }

    // One write to the pack produces several notifications, and a node inside
    // the model has no disk file of its own to fingerprint. Hash the whole tree
    // instead, so a repeated event for the same content is dropped.
    let signature = payloads
        .iter()
        .map(change_key)
        .collect::<Vec<_>>()
        .join("\n");
    if !should_forward_change(seen, &file, signature) {
        return;
    }

    if verbose {
        println!(
            "{} [Disk -> Studio] packed model: {} ({} payloads)",
            "[sync:out]".cyan().bold(),
            file.display().to_string().dimmed(),
            payloads.len()
        );
    }
    for payload in &payloads {
        broadcast_paced(clients, payload).await;
    }
}

/// Push every instance below `directory` into Studio, parent directories first.
///
/// Used when a whole tree appears at once: a folder moved in from outside the
/// project, or a rename the platform reported one side at a time. Each
/// `meta.yaml` becomes one `CREATE_INSTANCE` and each `init.luau` its script
/// content; sending a child before its parent would have Studio drop it.
async fn broadcast_directory_to_studio(
    directory: &Path,
    sync_engine: &SyncEngine,
    watch_dir: &Path,
    config: &RovueConfig,
    clients: &Arc<ClientRegistry>,
    seen: &mut HashMap<PathBuf, (String, Option<u64>, Instant)>,
    verbose: bool,
) {
    // A packed folder is one instance in a file; walking it for `meta.yaml`
    // finds nothing and would leave Studio without the instance.
    if crate::model_file::find_in_dir(directory).is_some() {
        broadcast_model_to_studio(
            directory,
            sync_engine,
            watch_dir,
            config,
            clients,
            seen,
            verbose,
        )
        .await;
        return;
    }

    let mut files: Vec<PathBuf> = WalkDir::new(directory)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .filter(|path| {
            matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some("meta.yaml") | Some("init.luau")
            )
        })
        .collect();
    files.sort_by_key(|path| path.components().count());

    for file in files {
        let Ok(Some(payload)) =
            sync_engine.process_file_change_with_config(&file, watch_dir, config)
        else {
            continue;
        };
        if !payload_is_in_sync_scope(&payload, config) {
            continue;
        }
        if verbose {
            println!(
                "{} [Disk -> Studio] {:?}: {}",
                "[sync:out]".cyan().bold(),
                payload.action,
                payload
                    .data
                    .get("path")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .bold()
            );
        }
        broadcast_paced(clients, &payload).await;
    }
}

/// Forward a filesystem rename as a rename, not as a removal plus creations.
///
/// The Studio instance keeps its identity (and every reference to it) when the
/// plugin renames it; destroying it and recreating the tree would leave the
/// project disconnected from anything that pointed at it.
#[allow(clippy::too_many_arguments)]
async fn forward_disk_rename(
    from: &Path,
    to: &Path,
    sync_engine: &SyncEngine,
    watch_dir: &Path,
    config: &RovueConfig,
    clients: &Arc<ClientRegistry>,
    seen: &mut HashMap<PathBuf, (String, Option<u64>, Instant)>,
    verbose: bool,
) {
    let instance_dir = |path: &Path| -> PathBuf {
        match path.file_name().and_then(|name| name.to_str()) {
            Some("meta.yaml") | Some("init.luau") => path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf(),
            _ => path.to_path_buf(),
        }
    };
    let from_dir = instance_dir(from);
    let to_dir = instance_dir(to);

    // The server's own rename (a Studio-originated move written to disk) comes
    // back through the watcher. Forwarding it would leave Studio renaming the
    // instance to the name it already has.
    if sync_engine.is_locked(from)
        || sync_engine.is_locked(to)
        || sync_engine.is_locked(&from_dir)
        || sync_engine.is_locked(&to_dir)
    {
        return;
    }

    // An atomic model write publishes `pack.rbxm.<pid>.tmp` over the real file,
    // so a pack edit arrives as a rename pair. There is no instance-level rename
    // to report: the destination's whole tree is what changed.
    if crate::model_file::is_packed_file(to) {
        if let Some(directory) = to.parent() {
            broadcast_model_to_studio(
                directory,
                sync_engine,
                watch_dir,
                config,
                clients,
                seen,
                verbose,
            )
            .await;
        }
        return;
    }
    if crate::model_file::is_packed_file(from)
        || crate::model_file::is_packed_temp(from)
        || crate::model_file::is_packed_temp(to)
    {
        return;
    }

    let old_path = SyncEngine::try_map_path_to_roblox(&from_dir, watch_dir, config)
        .filter(|path| path_is_writable_path(path, config));
    let new_path = SyncEngine::try_map_path_to_roblox(&to_dir, watch_dir, config)
        .filter(|path| path_is_writable_path(path, config));

    match (old_path, new_path) {
        (Some(old), Some(new)) if old != new => {
            let payload = SyncPayload::new(
                SyncAction::RenameInstance,
                json!({ "oldPath": old, "newPath": new }),
            );
            // The files moved; the references other instances hold were written
            // against the old path. Updating them here keeps the project whole
            // and means the next push resolves them.
            if let Err(error) = rewrite_instance_references(
                sync_engine,
                watch_dir,
                config,
                &old,
                Some(&new),
                &payload.transaction_id,
            ) {
                warn!(
                    "Failed to repair references after renaming {}: {}",
                    old, error
                );
            }
            if verbose {
                println!(
                    "{} [Disk -> Studio] RenameInstance: {} -> {}",
                    "[sync:out]".cyan().bold(),
                    old.bold(),
                    new.bold()
                );
            }
            if let Ok(json_str) = serde_json::to_string(&payload) {
                clients.broadcast(Message::Text(json_str));
            }
        }
        (None, Some(_)) => {
            // Moved in from outside the project: Studio has nothing to rename.
            broadcast_directory_to_studio(
                &to_dir,
                sync_engine,
                watch_dir,
                config,
                clients,
                seen,
                verbose,
            )
            .await;
        }
        (Some(old), None) => {
            let payload = SyncPayload::new(SyncAction::RemoveInstance, json!({ "path": old }));
            if let Err(error) = rewrite_instance_references(
                sync_engine,
                watch_dir,
                config,
                &old,
                None,
                &payload.transaction_id,
            ) {
                warn!(
                    "Failed to repair references after moving {} away: {}",
                    old, error
                );
            }
            if let Ok(json_str) = serde_json::to_string(&payload) {
                clients.broadcast(Message::Text(json_str));
            }
        }
        _ => {}
    }
}

/// A path the project may write to Studio: inside a rule and not ignored.
fn path_is_writable_path(path: &str, config: &RovueConfig) -> bool {
    crate::diff::path_is_in_sync_scope(path, config)
        && crate::diff::allows_disk_to_studio(path, config)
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

/// Merge a moved instance directory into an existing one.
///
/// There is no choice to make between the two copies: each file is either the
/// counterpart of a file in the other or the only one there is. A file the
/// destination does not have is taken from the source — this is what carries a
/// script's `init.luau` to the new path — a directory is merged the same way,
/// and the two descriptions of the instance are unioned instead of one
/// overwriting the other.
fn merge_instance_dirs(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        let from = entry.path();
        let to = destination.join(&name);

        if entry.file_type()?.is_dir() {
            merge_instance_dirs(&from, &to)?;
            continue;
        }
        if name == "meta.yaml" && to.exists() {
            merge_meta_files(&from, &to)?;
            continue;
        }
        if !to.exists() {
            fs::rename(&from, &to)?;
        }
    }
    Ok(())
}

/// Union two `meta.yaml` files that describe the same instance.
///
/// The destination — the copy written during this session — wins for every key
/// it states, and anything only the source describes is kept, so no property,
/// attribute or tag either side wrote is lost by the merge.
fn merge_meta_files(source: &Path, destination: &Path) -> Result<()> {
    let source_meta = MetaFile::load_from_file(source)?;
    let mut destination_meta = MetaFile::load_from_file(destination)?;

    for (key, value) in source_meta.properties {
        destination_meta.properties.entry(key).or_insert(value);
    }
    if let Some(attributes) = source_meta.attributes {
        let merged = destination_meta
            .attributes
            .get_or_insert_with(std::collections::BTreeMap::new);
        for (key, value) in attributes {
            merged.entry(key).or_insert(value);
        }
    }
    if let Some(tags) = source_meta.tags {
        let merged = destination_meta.tags.get_or_insert_with(Vec::new);
        for tag in tags {
            if !merged.contains(&tag) {
                merged.push(tag);
            }
        }
    }
    destination_meta.save_atomic(destination)
}

/// Write one Studio change into a packed model, if the path belongs to one.
///
/// Returns `Ok(true)` when the payload was about a model at all: the caller must
/// then stop, because the ordinary writer would create a `<model>/meta.yaml`
/// beside the pack file and split the instance the file is supposed to own.
///
/// `write: onPull` and `write: never` still return `true` (the path is a model);
/// they simply do not rewrite it. `live` is the only mode that acts on an event.
fn apply_studio_payload_to_model(
    payload: &SyncPayload,
    sync_engine: &SyncEngine,
    watch_dir: &Path,
    config: &RovueConfig,
) -> Result<bool> {
    let path = payload
        .data
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("");
    let rename = payload.action == SyncAction::RenameInstance;
    let (old_path, new_path) = if rename {
        (
            payload
                .data
                .get("oldPath")
                .and_then(Value::as_str)
                .unwrap_or(""),
            payload
                .data
                .get("newPath")
                .and_then(Value::as_str)
                .unwrap_or(""),
        )
    } else {
        (path, path)
    };
    if old_path.is_empty() {
        return Ok(false);
    }

    let old_dir = SyncEngine::map_roblox_to_disk(old_path, watch_dir, config);
    let Some((location, models)) = crate::model_file::location_for(watch_dir, config, &old_dir)
    else {
        return Ok(false);
    };

    if models.write != ModelWrite::Live {
        return Ok(true);
    }

    if !crate::diff::path_is_in_sync_scope(old_path, config)
        || !crate::diff::allows_studio_to_disk(old_path, config)
    {
        return Ok(true);
    }
    if rename
        && (!crate::diff::path_is_in_sync_scope(new_path, config)
            || !crate::diff::allows_studio_to_disk(new_path, config))
    {
        return Ok(true);
    }

    sync_engine.lock_path_with_transaction(&location.root_dir, &payload.transaction_id);
    sync_engine.lock_path_with_transaction(&location.file, &payload.transaction_id);

    let mut packed = match crate::model_file::PackedModel::read(
        &location.root_dir,
        location.file.clone(),
        location.format,
    ) {
        Ok(packed) => packed,
        Err(error) => {
            warn!(
                "Refusing to touch unreadable packed model '{}': {error}",
                location.file.display()
            );
            return Ok(true);
        }
    };

    let class_name = payload
        .data
        .get("ClassName")
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            packed
                .dom
                .get_by_ref(packed.root_ref)
                .map(|instance| instance.class.as_str())
                .unwrap_or("Folder")
        })
        .to_string();

    match payload.action {
        SyncAction::RemoveInstance => {
            if old_dir == location.root_dir {
                // Removing the model instance removes the folder that holds the
                // file: there is no instance left to describe.
                sync_engine.lock_removal(&location.root_dir);
                sync_engine.lock_removal(&location.file);
                let _ = fs::remove_dir_all(&location.root_dir);
                return Ok(true);
            }
            if let Some(referent) = crate::model_file::find_instance_ref(
                &packed.dom,
                packed.root_ref,
                &location.root_dir,
                &old_dir,
            ) {
                packed.dom.destroy(referent);
            }
        }
        SyncAction::RenameInstance => {
            let new_dir = SyncEngine::map_roblox_to_disk(new_path, watch_dir, config);
            if old_dir == location.root_dir {
                if new_dir != old_dir {
                    if let Some(parent) = new_dir.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    sync_engine.lock_path_with_transaction(&new_dir, &payload.transaction_id);
                    fs::rename(&old_dir, &new_dir)?;
                    sync_engine.lock_path_with_transaction(&new_dir, &payload.transaction_id);
                }
                if let Some(root) = packed.dom.get_by_ref_mut(packed.root_ref) {
                    root.name = new_dir
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default();
                }
                let new_file = new_dir.join(
                    location
                        .file
                        .file_name()
                        .unwrap_or_else(|| std::ffi::OsStr::new("pack.rbxm")),
                );
                let roots = packed.dom.root().children().to_vec();
                crate::model_file::write_dom(&mut packed.dom, &roots, &new_file)?;
                sync_engine.lock_path_with_transaction(&new_file, &payload.transaction_id);
                return Ok(true);
            }
            if let Some(referent) = crate::model_file::find_instance_ref(
                &packed.dom,
                packed.root_ref,
                &location.root_dir,
                &old_dir,
            ) {
                let name = new_dir
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                if let Some(instance) = packed.dom.get_by_ref_mut(referent) {
                    instance.name = name;
                }
            }
        }
        SyncAction::UpdateScript => {
            if let Some(referent) = crate::model_file::find_instance_ref(
                &packed.dom,
                packed.root_ref,
                &location.root_dir,
                &old_dir,
            ) {
                let source = payload
                    .data
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                crate::model_file::apply_studio_state(
                    &mut packed.dom,
                    referent,
                    &class_name,
                    None,
                    &[],
                    None,
                    &[],
                    None,
                    Some(source),
                );
            }
        }
        SyncAction::CreateInstance | SyncAction::UpdateProperty => {
            let referent = crate::model_file::ensure_instance(
                &mut packed.dom,
                packed.root_ref,
                &location.root_dir,
                &old_dir,
                &class_name,
            );
            let properties = payload
                .data
                .get("Properties")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect::<BTreeMap<_, _>>()
                });
            let attributes = payload
                .data
                .get("Attributes")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect::<BTreeMap<_, _>>()
                });
            let reset: Vec<String> = payload
                .data
                .get("ResetProperties")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let removed: Vec<String> = payload
                .data
                .get("RemovedAttributes")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let tags: Option<Vec<String>> =
                payload
                    .data
                    .get("Tags")
                    .and_then(Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    });
            crate::model_file::apply_studio_state(
                &mut packed.dom,
                referent,
                &class_name,
                properties.as_ref(),
                &reset,
                attributes.as_ref(),
                &removed,
                tags.as_deref(),
                None,
            );
        }
        _ => return Ok(true),
    }

    // The root name is the folder name, never whatever an old export wrote.
    let root_name = location
        .root_dir
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    if let Some(root) = packed.dom.get_by_ref_mut(packed.root_ref) {
        root.name = root_name;
    }
    let roots = packed.dom.root().children().to_vec();
    crate::model_file::write_dom(&mut packed.dom, &roots, &location.file)?;
    sync_engine.lock_path_with_transaction(&location.root_dir, &payload.transaction_id);
    sync_engine.lock_path_with_transaction(&location.file, &payload.transaction_id);
    Ok(true)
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
    // Scope and direction: `mode: toStudio` and `ownership: disk|vendor` refuse
    // this write as firmly as an unruly path does.
    let writable = |path: &str| {
        crate::diff::path_is_in_sync_scope(path, config)
            && crate::diff::allows_studio_to_disk(path, config)
    };
    if !writable(path_str) {
        // A rename carries no `path` at all: its two sides are `oldPath` and
        // `newPath`, and either of them belonging to the project is enough to
        // act on. Judging only the source dropped every move that came *from* an
        // unscoped place into a synced one, which is the case where the disk
        // copy has to start existing.
        let some_side_in_scope = ["oldPath", "newPath"].iter().any(|key| {
            payload
                .data
                .get(*key)
                .and_then(|value| value.as_str())
                .is_some_and(writable)
        });
        if !some_side_in_scope {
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

    if apply_studio_payload_to_model(&payload, sync_engine, watch_dir, config)? {
        return Ok(());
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
                        // A Studio snapshot describes everything an instance
                        // holds, computed members included. Only a property the
                        // engine lets a script write, and that is not a lossy
                        // view of another canonical property, belongs in a
                        // project file: `Mass`, `ExtentsSize` and
                        // `AssemblyRootPart` are derived from the assembly, and
                        // writing them back restates (or contradicts) the engine.
                        // This is the same gate the pull path uses.
                        if !ReflectionEngine::is_writable_property(&meta.class_name, k)
                            || ReflectionEngine::is_derived_alias_property(&meta.class_name, k)
                        {
                            continue;
                        }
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
                            // A property that came back to the engine's default
                            // has to leave the file: the disk describes what an
                            // instance *is*, and a value the engine already
                            // produces says nothing. An unknown default keeps
                            // its value, which is why this compares against the
                            // engine capture and never against the reflection
                            // database — a stale table must not be able to drop
                            // a real value.
                            if !ReflectionEngine::never_treated_as_default(&canonical_key)
                                && !ReflectionEngine::is_protected_property(&meta.class_name, k)
                                && ReflectionEngine::is_captured_default(&meta.class_name, k, v)
                            {
                                meta.properties.remove(&canonical_key);
                                continue;
                            }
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

                // The plugin names the properties it watched return to their
                // class default, because the file has to lose the key instead of
                // restating the default. It knows this from the live engine, so
                // it works with or without a capture on this side.
                if let Some(reset) = payload
                    .data
                    .get("ResetProperties")
                    .and_then(|v| v.as_array())
                {
                    for name in reset.iter().filter_map(|value| value.as_str()) {
                        // Protective: a protected property is never silently
                        // dropped to a default this side cannot vouch for, so a
                        // reset for one is a no-op ("keep the current value")
                        // rather than a removal.
                        if ReflectionEngine::never_treated_as_default(name)
                            || ReflectionEngine::is_protected_property(&meta.class_name, name)
                        {
                            continue;
                        }
                        let canonical_key =
                            ReflectionEngine::canonicalize_property_name(&meta.class_name, name);
                        meta.properties.remove(&canonical_key);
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
                let meta_path = dir_path.join("meta.yaml");
                let script_path = dir_path.join("init.luau");
                sync_engine.lock_path_with_transaction(&dir_path, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&meta_path, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&script_path, &payload.transaction_id);
                // A deletion event can arrive before the post-removal locks run;
                // a removal lock holds no fingerprint and covers that gap.
                sync_engine.lock_removal(&dir_path);
                sync_engine.lock_removal(&meta_path);
                sync_engine.lock_removal(&script_path);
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
                    sync_engine.lock_path_with_transaction(&meta_path, &payload.transaction_id);
                    sync_engine.lock_path_with_transaction(&script_path, &payload.transaction_id);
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
                let old_meta = old_dir.join("meta.yaml");
                let old_script = old_dir.join("init.luau");
                let new_meta = new_dir.join("meta.yaml");
                let new_script = new_dir.join("init.luau");
                sync_engine.lock_path_with_transaction(&old_dir, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&old_meta, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&old_script, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&new_dir, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&new_meta, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&new_script, &payload.transaction_id);

                if !writable(new_path) {
                    // A destination no rule owns is a move *out* of the project.
                    // Carrying the files to the mirrored path the permissive
                    // mapping invents would leave a stray tree inside the watch
                    // directory that no rule describes — the one thing every
                    // other writer here refuses to do. The disk copy goes.
                    if old_dir.exists() {
                        warn!(
                            "Instance moved out of the project's sync rules: removing {:?}",
                            old_dir
                        );
                        rewrite_instance_references(
                            sync_engine,
                            watch_dir,
                            config,
                            old_path,
                            None,
                            &payload.transaction_id,
                        )?;
                        let _ = fs::remove_dir_all(&old_dir);
                    }
                } else if old_dir.exists() {
                    fs::create_dir_all(new_dir.parent().unwrap_or_else(|| Path::new(".")))?;
                    if new_dir.exists() {
                        // The destination can already be there: a batch carries
                        // no order, and Studio reports a reparent from both
                        // sides, so an addition may have written the new path
                        // first. `fs::rename` refuses that — on Windows even for
                        // an empty directory — and a failure there ended the
                        // whole websocket session. Merging keeps both copies,
                        // which is what carries a script's `init.luau`.
                        warn!(
                            "Instance moved onto the existing directory {:?}: merging {:?} into it",
                            new_dir, old_dir
                        );
                        merge_instance_dirs(&old_dir, &new_dir)?;
                        let _ = fs::remove_dir_all(&old_dir);
                    } else {
                        fs::rename(&old_dir, &new_dir)?;
                    }
                    rewrite_instance_references(
                        sync_engine,
                        watch_dir,
                        config,
                        old_path,
                        Some(new_path),
                        &payload.transaction_id,
                    )?;
                }

                sync_engine.lock_path_with_transaction(&old_dir, &payload.transaction_id);
                sync_engine.lock_path_with_transaction(&new_dir, &payload.transaction_id);
            }
        }
        _ => {}
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn an_unfinished_handshake_is_a_health_probe_and_not_an_error() {
        let probe =
            RovueError::Generic("WebSocket protocol error: Handshake not finished".to_string());
        assert!(is_health_probe(&probe));

        let real = RovueError::Generic("WebSocket protocol error: Invalid message".to_string());
        assert!(!is_health_probe(&real));
    }

    #[test]
    fn a_pinned_server_refuses_a_different_place() {
        let hello = json!({ "placeId": 1234 });
        assert_eq!(refused_place(4321, &hello), Some(1234));
        assert_eq!(refused_place(1234, &hello), None);

        // Unpinned servers keep serving every place.
        assert_eq!(refused_place(0, &hello), None);

        // A plugin that does not report a place is let through rather than
        // locked out by an upgrade.
        assert_eq!(refused_place(4321, &json!({})), None);
    }

    #[tokio::test]
    async fn the_newest_plugin_claims_the_studio_slot() {
        let active = StdMutex::new(None);
        let first = ClientId::next();
        let claim = claim_studio_session(&active, first, "0.1.6");
        assert!(claim.won);
        assert!(claim.active_version.is_none());

        // A second copy at the same version must not steal a running session.
        let second = ClientId::next();
        let claim = claim_studio_session(&active, second, "0.1.6");
        assert!(!claim.won);
        assert_eq!(claim.active_version.as_deref(), Some("0.1.6"));

        // A newer copy displaces it and names the session to close.
        let claim = claim_studio_session(&active, second, "0.1.7");
        assert!(claim.won);
        assert_eq!(claim.previous_client_id, Some(first));

        // A repeated hello from the owner keeps the slot without a notice.
        let claim = claim_studio_session(&active, second, "0.1.7");
        assert!(claim.won);
        assert!(claim.active_version.is_none());
    }

    #[test]
    fn only_a_newer_plugin_version_displaces_the_active_session() {
        assert!(plugin_version_is_newer("0.1.6", "0.1.5"));
        assert!(plugin_version_is_newer("v0.1.10", "0.1.9"));
        assert!(plugin_version_is_newer("1.0.0", "0.99.99"));
        assert!(plugin_version_is_newer("0.1.6-dev", "0.1.5"));
        assert!(!plugin_version_is_newer("0.1.5", "0.1.6"));
        // Equal versions keep the first session: a duplicate copy must not
        // steal a running connection.
        assert!(!plugin_version_is_newer("0.1.6", "0.1.6"));
        assert!(!plugin_version_is_newer("garbage", "0.1.6"));
        assert!(!plugin_version_is_newer("0.1.6", "garbage"));
    }

    #[test]
    fn a_workspace_diff_ignores_everything_outside_its_sources() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        fs::create_dir_all(root.join("packages/plugin/src/Handlers")).unwrap();
        fs::create_dir_all(root.join(".git/hooks")).unwrap();
        fs::write(root.join("README.md"), "docs").unwrap();
        fs::write(
            root.join("packages/plugin/rovue.yaml"),
            "root: src\ntree:\n  - src: src\n    target: game.Workspace.Nodeal\n",
        )
        .unwrap();

        let workspace = crate::config::load_workspace(root).expect("workspace loads");
        let source = root.join("packages/plugin/src");
        let dom = parse_disk_tree(root, std::slice::from_ref(&source), &workspace.config, root)
            .expect("disk tree");
        let diffs = crate::diff::DiffEngine::compute_diff(&dom, &[], root, &workspace.config);
        let paths: Vec<&str> = diffs.iter().map(|diff| diff.path.as_str()).collect();

        assert_eq!(
            paths,
            vec!["Workspace/Nodeal", "Workspace/Nodeal/Handlers"],
            ".git, README and the workspace root itself are not project content"
        );

        let config_dir = root.join("packages/plugin");
        let targets = workspace_watch_targets(
            std::slice::from_ref(&source),
            root,
            std::slice::from_ref(&config_dir),
        );
        assert!(targets
            .iter()
            .any(|(path, mode)| path == &source && matches!(mode, RecursiveMode::Recursive)));
        assert!(targets
            .iter()
            .any(|(path, mode)| { path == root && matches!(mode, RecursiveMode::NonRecursive) }));
        assert!(targets.iter().any(|(path, _)| path == &config_dir));
        assert!(
            !targets.iter().any(|(path, _)| path == &root.join(".git")),
            "the workspace root must never be watched recursively"
        );
    }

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

    #[test]
    fn snapshot_assembly_in_order() {
        let mut a = SnapshotAssembly::new();
        a.push(None, 1, 2, vec![]).unwrap();
        a.push(None, 2, 2, vec![]).unwrap();
        assert!(a.is_complete());
        let out = a.finish().unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn snapshot_assembly_reordered() {
        let mut a = SnapshotAssembly::new();
        a.push(None, 2, 2, vec![]).unwrap();
        assert!(!a.is_complete());
        a.push(None, 1, 2, vec![]).unwrap();
        assert!(a.is_complete());
        a.finish().unwrap();
    }

    #[test]
    fn snapshot_assembly_duplicate_chunk_does_not_double_append() {
        let inst = crate::diff::StudioInstanceSnapshot {
            path: "P".to_string(),
            class_name: "Part".to_string(),
            properties: None,
            attributes: None,
            tags: None,
            script_content: None,
        };
        let mut a = SnapshotAssembly::new();
        a.push(None, 1, 1, vec![inst.clone()]).unwrap();
        a.push(None, 1, 1, vec![inst]).unwrap();
        let out = a.finish().unwrap();
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn snapshot_assembly_missing_chunk_never_finishes() {
        let mut a = SnapshotAssembly::new();
        a.push(None, 1, 2, vec![]).unwrap();
        assert!(!a.is_complete());
        assert!(a.finish().is_err());
    }

    #[test]
    fn snapshot_assembly_mismatched_id_discarded() {
        let mut a = SnapshotAssembly::new();
        a.push(Some("a".to_string()), 1, 1, vec![]).unwrap();
        // Different id is discarded; assembly stays single (id a) and incomplete
        // for total 1? Actually same chunk index? Use total 2 and chunk 2.
        a.push(Some("b".to_string()), 2, 2, vec![]).unwrap();
        // id mismatch discards chunk 2, so chunk 2 absent -> incomplete
        assert!(!a.is_complete());
    }

    #[test]
    fn snapshot_assembly_cap_exceeded_errors() {
        let mut a = SnapshotAssembly::new();
        // total chunks exceeds cap
        let res = a.push(None, 1, 10_001, vec![]);
        assert!(res.is_err());
    }

    #[test]
    fn snapshot_assembly_instance_cap_exceeded_errors() {
        // 250_001 instances exceeds cap
        let inst = crate::diff::StudioInstanceSnapshot {
            path: "P".to_string(),
            class_name: "Part".to_string(),
            properties: None,
            attributes: None,
            tags: None,
            script_content: None,
        };
        let mut a = SnapshotAssembly::new();
        let res = a.push(None, 1, 1, vec![inst; 250_001]);
        assert!(res.is_err());
    }

    /// A spawned task that never completes, standing in for a forward task. Its
    /// abort handle is what the registry stores; awaiting it after an eviction
    /// proves the task was actually stopped.
    fn pending_task() -> tokio::task::JoinHandle<()> {
        tokio::spawn(std::future::pending::<()>())
    }

    #[tokio::test]
    async fn paced_broadcast_waits_instead_of_evicting_a_busy_client() {
        let registry = Arc::new(ClientRegistry::new());
        let (tx, mut rx) = mpsc::channel::<Message>(1);
        let consumer = tokio::spawn(async move {
            while rx.recv().await.is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });

        let id = ClientId::next();
        registry.insert(id, tx, consumer.abort_handle());

        for index in 0..5 {
            broadcast_paced(
                &registry,
                &SyncPayload::new(SyncAction::Ack, json!({ "index": index })),
            )
            .await;
        }

        assert_eq!(
            registry.lock().len(),
            1,
            "a client that is merely busy processing a large tree must stay connected"
        );
        consumer.abort();
    }

    #[tokio::test]
    async fn broadcast_evicts_a_client_whose_queue_is_full() {
        let registry = ClientRegistry::new();
        // Capacity 1 so the second broadcast finds the queue full.
        let (tx, _rx) = mpsc::channel::<Message>(1);
        let task = pending_task();

        let id = ClientId::next();
        registry.insert(id, tx, task.abort_handle());

        registry.broadcast(Message::Text("one".to_string()));
        assert_eq!(registry.lock().len(), 1, "a client that still fits stays");

        registry.broadcast(Message::Text("two".to_string()));
        assert!(
            registry.lock().is_empty(),
            "a client that cannot keep up must be evicted"
        );
        assert!(
            task.await.unwrap_err().is_cancelled(),
            "eviction must abort the forward task, not just drop the sender"
        );
    }

    #[tokio::test]
    async fn broadcast_evicts_a_client_whose_forward_task_is_gone() {
        let registry = ClientRegistry::new();
        let (tx, rx) = mpsc::channel::<Message>(4);
        // Dropping the receiver is what a returning forward task looks like.
        drop(rx);
        let task = pending_task();
        registry.insert(ClientId::next(), tx, task.abort_handle());

        registry.broadcast(Message::Text("any".to_string()));
        assert!(registry.lock().is_empty());
        task.abort();
    }

    #[tokio::test]
    async fn the_registration_guard_removes_both_registries_on_drop() {
        let clients = Arc::new(ClientRegistry::new());
        let test_clients = Arc::new(ClientRegistry::new());
        let id = ClientId::next();

        let task = pending_task();
        let abort = task.abort_handle();
        let (tx, _rx) = mpsc::channel::<Message>(4);
        clients.insert(id, tx.clone(), abort.clone());
        // The same session registered as a test client shares the id.
        test_clients.insert(id, tx, abort);

        assert_eq!(clients.lock().len(), 1);
        assert_eq!(test_clients.lock().len(), 1);

        {
            let _guard = ClientGuard {
                id,
                clients: Arc::clone(&clients),
                test_clients: Arc::clone(&test_clients),
                active_studio: Arc::new(StdMutex::new(None)),
            };
        }

        assert!(
            clients.lock().is_empty(),
            "the guard must remove the Studio-client entry"
        );
        assert!(
            test_clients.lock().is_empty(),
            "the guard must remove the test-client entry"
        );
        assert!(
            task.await.unwrap_err().is_cancelled(),
            "the guard must abort the forward task"
        );
    }
}
