//! The capture path, exercised through the real server.
//!
//! `.rbxm`/`.rbxl` files and the public API dump both omit property defaults,
//! so a real engine is the only authority for them. That makes this wire path
//! load-bearing rather than incidental: it is what turns "Studio saw it once"
//! into the machine's capture file, and therefore what lets every later run —
//! with Studio closed, in any project — answer with real defaults instead of
//! `unknown`.
//!
//! These tests speak the protocol by hand, which is exactly what the Studio
//! plugin does, so they cover the contract itself: when the server asks, what
//! it does with the answer, and that it does not ask again once the machine has
//! a capture.
//!
//! The store is per-user, so each test points `ROVUE_DEFAULTS_DIR` at its own
//! temporary directory. Both tests share that process-wide variable, hence the
//! lock: they run one after the other instead of overwriting each other's store.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::defaults::{self, DefaultRegistry};
use rovue_core::protocol::{SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION};
use rovue_core::server::RovueServer;
use serde_json::json;
use std::net::TcpListener as StdTcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(10);

/// Serialises the two tests because `ROVUE_DEFAULTS_DIR` is process-wide. A
/// tokio mutex is used so the guard can legitimately span the test's awaits.
static STORE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A private machine store for one test, so the real user cache is never read
/// or written. The guard must live for the whole test.
async fn isolated_store(label: &str) -> tokio::sync::MutexGuard<'static, ()> {
    let guard = STORE_LOCK.lock().await;
    let directory = std::env::temp_dir().join(format!(
        "rovue-defaults-store-{}-{label}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", &directory);
    guard
}

/// What the plugin reports as the origin of a capture. Deliberately not a
/// Roblox-looking version string: an invented value is exactly what this file
/// exists to stop, and the label only has to identify the engine that answered.
const ENGINE: &str = "test-engine";

/// A project the server can treat as one: `rovue.yaml` at the root, a sync
/// directory inside it.
fn project(name: &str) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir(root.path().join("src")).expect("src");
    std::fs::write(root.path().join("rovue.yaml"), format!("name: {name}\n")).expect("rovue.yaml");
    let watch_dir = root.path().join("src");
    (root, watch_dir)
}

/// `run()` chooses the port itself, so the port is reserved first and handed in.
fn free_port() -> u16 {
    StdTcpListener::bind("127.0.0.1:0")
        .expect("probe")
        .local_addr()
        .expect("addr")
        .port()
}

async fn connect(port: u16) -> Socket {
    let url = format!("ws://127.0.0.1:{port}");
    for _ in 0..100 {
        if let Ok((socket, _)) = tokio_tungstenite::connect_async(&url).await {
            return socket;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("server never accepted a connection on {url}");
}

async fn next_payload(socket: &mut Socket) -> SyncPayload {
    loop {
        let message = tokio::time::timeout(WAIT, socket.next())
            .await
            .expect("a payload arrived in time")
            .expect("the socket stayed open")
            .expect("a readable frame");
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).expect("a decodable payload");
        }
    }
}

/// Waits for one action, skipping the traffic a real connection also carries
/// (its own `CLIENT_HELLO` echoed back, the handshake, tree payloads).
async fn payload_with_action(socket: &mut Socket, action: SyncAction) -> SyncPayload {
    for _ in 0..50 {
        let payload = next_payload(socket).await;
        if payload.action == action {
            return payload;
        }
    }
    panic!("no {action:?} arrived");
}

async fn say_hello(socket: &mut Socket, transaction_id: &str) {
    let hello = SyncPayload {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        transaction_id: transaction_id.to_string(),
        source: "STUDIO".to_string(),
        action: SyncAction::ClientHello,
        data: json!({ "placeId": 0, "jobId": "" }),
    };
    socket
        .send(Message::Text(serde_json::to_string(&hello).unwrap()))
        .await
        .expect("hello sent");
}

async fn send_capture_chunk(
    socket: &mut Socket,
    engine_version: &str,
    chunk_index: u64,
    total_chunks: u64,
    classes: serde_json::Value,
) {
    let chunk = SyncPayload {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        transaction_id: format!("capture-{chunk_index}"),
        source: "STUDIO".to_string(),
        action: SyncAction::DefaultsCapture,
        data: json!({
            "engineVersion": engine_version,
            "chunkIndex": chunk_index,
            "totalChunks": total_chunks,
            "classes": classes,
        }),
    };
    socket
        .send(Message::Text(serde_json::to_string(&chunk).unwrap()))
        .await
        .expect("capture chunk sent");
}

async fn wait_for_file(path: &Path) -> bool {
    for _ in 0..100 {
        if path.is_file() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

async fn serve(root: &Path, watch_dir: &Path, port: u16) {
    let config = RovueConfig::load_from_dir(root).expect("a valid rovue.yaml");
    let server = RovueServer::new(
        config,
        "127.0.0.1",
        port,
        watch_dir,
        None,
        false,
        false,
        false,
    );
    tokio::spawn(async move {
        let _ = server.run().await;
    });
}

#[tokio::test]
async fn a_chunked_capture_lands_in_the_machine_store_as_a_usable_file() {
    let _store = isolated_store("chunked").await;
    let (root, watch_dir) = project("Capture");
    let port = free_port();
    serve(root.path(), &watch_dir, port).await;

    let mut socket = connect(port).await;
    let handshake = next_payload(&mut socket).await;
    assert_eq!(handshake.action, SyncAction::SyncHandshake);

    say_hello(&mut socket, "studio-1").await;
    let request = payload_with_action(&mut socket, SyncAction::DefaultsRequest).await;
    let asked: Vec<&str> = request.data["classes"]
        .as_array()
        .expect("the request names the classes it wants")
        .iter()
        .filter_map(|class| class.as_str())
        .collect();
    assert!(
        asked.contains(&"Part") && asked.contains(&"Script"),
        "the request must cover the classes a project syncs, got {} class(es)",
        asked.len()
    );

    // Two chunks, like the plugin streams them: the file must not appear before
    // the last one, because half a capture would look like a complete answer.
    send_capture_chunk(
        &mut socket,
        ENGINE,
        1,
        2,
        json!({ "Script": { "Enabled": true, "Source": "" } }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let capture_path = defaults::capture_path().expect("a machine store");
    assert!(
        !capture_path.exists(),
        "the first chunk must not be written out on its own"
    );
    assert!(
        !root.path().join(defaults::FILE_NAME).exists(),
        "the capture must not be written into the project workspace"
    );

    send_capture_chunk(
        &mut socket,
        ENGINE,
        2,
        2,
        json!({ "Part": { "Color": "#A3A2A5", "Anchored": false } }),
    )
    .await;

    assert!(
        wait_for_file(&capture_path).await,
        "the last chunk must produce {}",
        capture_path.display()
    );
    let registry = DefaultRegistry::load(&capture_path).expect("a readable capture");
    assert_eq!(registry.studio_version(), Some(ENGINE));
    assert_eq!(registry.source(), Some("rovue-plugin"));
    assert_eq!(registry.class_count(), 2);
    assert_eq!(registry.property_count(), 4);
    assert_eq!(registry.get("Script", "Enabled"), Some(&json!(true)));
    assert_eq!(registry.get("Part", "Color"), Some(&json!("#A3A2A5")));
    // `Anchored: false` is a value, not an absence: a captured default that
    // happens to equal the invented fallback must still be recorded, because
    // the point of the file is to stop guessing.
    assert_eq!(registry.get("Part", "Anchored"), Some(&json!(false)));
}

#[tokio::test]
async fn a_machine_that_already_has_a_capture_is_not_asked_again() {
    let _store = isolated_store("seeded").await;
    let (root, watch_dir) = project("AlreadyCaptured");
    let mut seeded =
        DefaultRegistry::with_origin(Some(ENGINE.to_string()), Some("rovue-plugin".to_string()));
    seeded.insert("Script", "Enabled", json!(true));
    seeded
        .save(&defaults::capture_path().expect("a machine store"))
        .expect("seed the capture");

    let port = free_port();
    serve(root.path(), &watch_dir, port).await;

    let mut socket = connect(port).await;
    assert_eq!(
        next_payload(&mut socket).await.action,
        SyncAction::SyncHandshake
    );
    say_hello(&mut socket, "studio-2").await;

    // Asking again would re-probe hundreds of classes on every reconnect for an
    // answer the project already holds.
    let mut saw_hello_echo = false;
    for _ in 0..10 {
        let payload = next_payload(&mut socket).await;
        match payload.action {
            SyncAction::DefaultsRequest => {
                panic!("the server asked for a capture this machine already has")
            }
            SyncAction::ClientHello => saw_hello_echo = true,
            _ => {}
        }
        if saw_hello_echo {
            break;
        }
    }
    assert!(saw_hello_echo, "the hello was never acknowledged");
}
