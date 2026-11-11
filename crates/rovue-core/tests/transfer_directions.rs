//! The two transfer directions must be opposites.
//!
//! The plugin runs inside Roblox Studio, so its "pull" brings the disk's
//! content into Studio and its "push" sends Studio's content out to the disk.
//! The CLI does the opposite, because there the disk is the working copy.
//!
//! This test drives the real server over the real protocol with a fake Studio
//! client, and asserts that each direction really moves the content the way it
//! claims to:
//!
//! * KEEP_DISK  (the plugin's Pull)  -> the studio receives the disk's tree;
//! * KEEP_STUDIO (the plugin's Push)  -> the disk receives the studio's tree.
//!
//! Both directions run in one test on purpose: the server resolves the project
//! from the working directory, and the working directory is process-wide.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::protocol::{SyncAction, SyncPayload};
use rovue_core::server::RovueServer;
use serde_json::json;
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(10);
const DISK_INSTANCE: &str = "ReplicatedStorage/Thing";

fn free_port() -> u16 {
    StdTcpListener::bind("127.0.0.1:0")
        .expect("probe bind")
        .local_addr()
        .expect("probe addr")
        .port()
}

async fn try_connect(port: u16) -> Option<Socket> {
    let url = format!("ws://127.0.0.1:{port}");
    for _ in 0..100 {
        if let Ok((socket, _)) = tokio_tungstenite::connect_async(&url).await {
            return Some(socket);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    None
}

async fn connect(port: u16) -> Socket {
    try_connect(port)
        .await
        .unwrap_or_else(|| panic!("server never accepted a connection on 127.0.0.1:{port}"))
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

/// Collects every frame that arrives within the window, so a burst of
/// broadcasts can be inspected at once.
async fn drain(socket: &mut Socket, window: Duration) -> Vec<SyncPayload> {
    let mut frames = Vec::new();
    while let Ok(Some(Ok(message))) = tokio::time::timeout(window, socket.next()).await {
        if let Message::Text(text) = message {
            if let Ok(payload) = serde_json::from_str::<SyncPayload>(&text) {
                frames.push(payload);
            }
        }
    }
    frames
}

async fn send_studio(socket: &mut Socket, action: SyncAction, data: serde_json::Value) {
    let payload = SyncPayload {
        protocol_version: rovue_core::protocol::CURRENT_PROTOCOL_VERSION,
        transaction_id: format!("fake-{:?}-{}", action, std::process::id()),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(
            serde_json::to_string(&payload).expect("a serializable payload"),
        ))
        .await
        .expect("payload sent");
}

async fn say_hello(socket: &mut Socket) {
    send_studio(
        socket,
        SyncAction::ClientHello,
        json!({ "placeId": 0, "jobId": "" }),
    )
    .await;
}

async fn boot_server(config: RovueConfig) -> (u16, tokio::task::JoinHandle<()>) {
    for _attempt in 0..2 {
        let port = free_port();
        let server = RovueServer::new(
            config.clone(),
            "127.0.0.1",
            port,
            Path::new("src"),
            None,
            false,
            false,
            false,
        );
        let handle = tokio::spawn(async move {
            let _ = server.run().await;
        });

        tokio::time::sleep(Duration::from_millis(100)).await;
        if try_connect(port).await.is_some() {
            return (port, handle);
        }
        handle.abort();
    }
    panic!("server never bound a discovered port");
}

async fn wait_for_file(path: &Path, predicate: impl Fn(&str) -> bool) -> String {
    for _ in 0..200 {
        if let Ok(content) = std::fs::read_to_string(path) {
            if predicate(&content) {
                return content;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    std::fs::read_to_string(path).unwrap_or_else(|error| format!("<unreadable: {error}>"))
}

#[tokio::test]
async fn the_two_directions_are_opposites() {
    let project = tempfile::tempdir().expect("temp dir");
    // Defaults live once per machine: point the store at an empty directory so
    // a developer's real capture cannot change what this test writes.
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: Directions\n").expect("rovue.yaml");

    let thing_dir = project
        .path()
        .join("src")
        .join("ReplicatedStorage")
        .join("Thing");
    std::fs::create_dir_all(&thing_dir).expect("thing dir");
    let meta_path = thing_dir.join("meta.yaml");
    std::fs::write(
        &meta_path,
        "ClassName: Part\nProperties:\n  Anchored: true\n",
    )
    .expect("meta.yaml");

    let config = RovueConfig::default_project(Some("Directions"));
    let (port, handle) = boot_server(config).await;

    // -- Direction 1: the disk wins. This is the plugin's Pull: the studio
    // must receive the disk's tree.
    {
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let _ = drain(&mut socket, Duration::from_millis(300)).await;

        send_studio(
            &mut socket,
            SyncAction::ForceOverwriteStudio,
            json!({ "choice": "KEEP_DISK" }),
        )
        .await;

        // A push mirrors the disk, so the server asks what Studio holds now to
        // know what the project no longer contains.
        let request = next_payload(&mut socket).await;
        assert_eq!(
            request.action,
            SyncAction::RequestSnapshot,
            "a forced push must ask for the current Studio tree: {request:?}"
        );
        // Studio holds an instance the disk no longer has: the mirror must
        // remove it before writing the disk's tree.
        send_studio(
            &mut socket,
            SyncAction::StudioSnapshot,
            json!({
                "instances": [{
                    "path": "ReplicatedStorage/Ghost",
                    "ClassName": "Part",
                    "Properties": {},
                    "Attributes": {},
                    "Tags": [],
                    "ScriptContent": null
                }],
                "chunkIndex": 1,
                "totalChunks": 1
            }),
        )
        .await;

        let frames = drain(&mut socket, Duration::from_millis(600)).await;
        let removed: Vec<&str> = frames
            .iter()
            .filter(|frame| frame.action == SyncAction::RemoveInstance)
            .filter_map(|frame| frame.data.get("path").and_then(|value| value.as_str()))
            .collect();
        assert_eq!(
            removed,
            vec!["ReplicatedStorage/Ghost"],
            "a forced push must delete instances the disk does not have: {frames:#?}"
        );
        let created: Vec<&str> = frames
            .iter()
            .filter(|frame| frame.action == SyncAction::CreateInstance)
            .filter_map(|frame| frame.data.get("path").and_then(|value| value.as_str()))
            .collect();
        assert!(
            created.contains(&DISK_INSTANCE),
            "the disk's tree must reach the studio, got: {created:?}\nframes: {frames:#?}"
        );
    }

    // -- Direction 2: the studio wins. This is the plugin's Push: the disk
    // must receive the studio's tree.
    {
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let _ = drain(&mut socket, Duration::from_millis(300)).await;

        send_studio(
            &mut socket,
            SyncAction::ForceOverwriteDisk,
            json!({ "choice": "KEEP_STUDIO" }),
        )
        .await;

        // The server has no snapshot yet, so it asks the studio for one.
        let request = next_payload(&mut socket).await;
        assert_eq!(
            request.action,
            SyncAction::RequestSnapshot,
            "the server must ask the studio for its snapshot: {request:?}"
        );

        // The studio answers with a tree that contradicts the disk.
        send_studio(
            &mut socket,
            SyncAction::StudioSnapshot,
            json!({
                "instances": [{
                    "path": DISK_INSTANCE,
                    "ClassName": "Part",
                    "Properties": { "Anchored": false },
                    "Attributes": {},
                    "Tags": [],
                    "ScriptContent": null
                }],
                "chunkIndex": 1,
                "totalChunks": 1
            }),
        )
        .await;

        let meta = wait_for_file(&meta_path, |content| content.contains("Anchored: false")).await;
        assert!(
            meta.contains("Anchored: false"),
            "the studio's tree must reach the disk, got: {meta}"
        );
    }

    // ---- Robustness scenarios (same project / cwd, run sequentially) ----

    // Reset disk for scenario 2/3.
    std::fs::write(
        &meta_path,
        "ClassName: Part\nProperties:\n  Anchored: true\n",
    )
    .expect("reset meta.yaml");

    // Scenario 2: an earlier snapshot is never replayed for a later pull.
    // Instances created since it was taken would otherwise look deleted.
    {
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let _ = drain(&mut socket, Duration::from_millis(300)).await;

        send_studio(
            &mut socket,
            SyncAction::StudioSnapshot,
            json!({
                "instances": [{
                    "path": DISK_INSTANCE,
                    "ClassName": "Part",
                    "Properties": { "Anchored": false },
                    "Attributes": {},
                    "Tags": [],
                    "ScriptContent": null
                }],
                "chunkIndex": 1,
                "totalChunks": 1
            }),
        )
        .await;
        let _ = drain(&mut socket, Duration::from_millis(300)).await;

        send_studio(
            &mut socket,
            SyncAction::ForceOverwriteDisk,
            json!({ "choice": "KEEP_STUDIO" }),
        )
        .await;

        // The pull must not apply the snapshot sent above: it asks for a new
        // one, and only that answer reaches the disk.
        let request = next_payload(&mut socket).await;
        assert_eq!(
            request.action,
            SyncAction::RequestSnapshot,
            "a pull must ask for a fresh snapshot even when one was received earlier: {request:?}"
        );
        send_studio(
            &mut socket,
            SyncAction::StudioSnapshot,
            json!({
                "instances": [{
                    "path": DISK_INSTANCE,
                    "ClassName": "Part",
                    "Properties": { "Anchored": true },
                    "Attributes": {},
                    "Tags": [],
                    "ScriptContent": null
                }],
                "chunkIndex": 1,
                "totalChunks": 1
            }),
        )
        .await;

        let frames = drain(&mut socket, Duration::from_millis(600)).await;
        let acked = frames.iter().any(|f| {
            f.action == SyncAction::Ack
                && f.data.get("status").and_then(|v| v.as_str()) == Some("success")
                && f.data.get("action").and_then(|v| v.as_str()) == Some("FORCE_OVERWRITE_DISK")
        });
        assert!(acked, "client must receive an ACK, got: {frames:#?}");

        let meta = std::fs::read_to_string(&meta_path).expect("read meta");
        assert!(
            meta.contains("Anchored: true"),
            "disk must hold the fresh answer, not the earlier snapshot, got: {meta}"
        );
    }

    // Reset disk for scenario 3.
    std::fs::write(
        &meta_path,
        "ClassName: Part\nProperties:\n  Anchored: true\n",
    )
    .expect("reset meta.yaml");

    // Scenario 3: an empty answer to the fresh request does not wipe the disk.
    {
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let _ = drain(&mut socket, Duration::from_millis(300)).await;

        send_studio(
            &mut socket,
            SyncAction::StudioSnapshot,
            json!({
                "instances": [],
                "chunkIndex": 1,
                "totalChunks": 1
            }),
        )
        .await;
        let _ = drain(&mut socket, Duration::from_millis(300)).await;

        send_studio(
            &mut socket,
            SyncAction::ForceOverwriteDisk,
            json!({ "choice": "KEEP_STUDIO" }),
        )
        .await;
        let request = next_payload(&mut socket).await;
        assert_eq!(request.action, SyncAction::RequestSnapshot);
        send_studio(
            &mut socket,
            SyncAction::StudioSnapshot,
            json!({ "instances": [], "chunkIndex": 1, "totalChunks": 1 }),
        )
        .await;
        let _ = drain(&mut socket, Duration::from_millis(600)).await;

        let meta = std::fs::read_to_string(&meta_path).expect("read meta");
        assert!(
            meta.contains("Anchored: true"),
            "an empty snapshot must not wipe the disk, got: {meta}"
        );
    }

    handle.abort();
    drop(project);
}
