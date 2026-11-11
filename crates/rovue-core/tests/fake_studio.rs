//! Headless end-to-end integration test: a FAKE Studio client
//! (tokio-tungstenite) talks to the real Rovue server in-process, with no
//! Roblox Studio involved. It drives the actual wire protocol so the path is
//! exercised end to end:
//!
//!     handshake -> initial snapshot -> inbound mutation applied to disk ->
//!     (no success ack from the server today; see report) -> clean disconnect
//!
//! Reuses the harness patterns of `defaults_live_sync.rs` / `moving_an_instance...`:
//! free port, loopback-only, no fixed ports, process stands in the project.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::protocol::{SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION};
use rovue_core::server::RovueServer;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::collections::HashSet;
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(10);

fn free_port() -> u16 {
    // Bind to discover, then drop: the discovery listener must not stay open
    // or the server's own bind can race it. Retry once on that race at the
    // call site (see `boot`).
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

async fn send_studio(socket: &mut Socket, action: SyncAction, data: serde_json::Value) {
    let payload = SyncPayload {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        transaction_id: format!("fake-{:?}-{}", action, std::process::id()),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(serde_json::to_string(&payload).unwrap()))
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

/// Polls until a path matches, because the write happens on the server's own task.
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

async fn wait_for_absent(path: &Path) -> bool {
    for _ in 0..200 {
        if !path.exists() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    !path.exists()
}

/// Boot an in-process server on a loopback port discovered via port 0, retrying
/// once on the (unlikely) bind race. Returns the port and the task handle.
async fn boot_server(
    config: RovueConfig,
    _project_root: &Path,
) -> (u16, tokio::task::JoinHandle<()>) {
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

        // Give the listener a moment, then make sure it actually accepted.
        tokio::time::sleep(Duration::from_millis(100)).await;
        if try_connect(port).await.is_some() {
            // Keep that probe's socket open? We need a fresh one for the test;
            // reconnecting is cheap because the server accepts many clients.
            // Abort the probe by dropping it (already moved out and dropped).
            return (port, handle);
        }
        handle.abort();
    }
    panic!("server never bound a discovered port");
}

#[tokio::test]
async fn fake_studio_full_wire_roundtrip() {
    let project = tempfile::tempdir().expect("temp dir");
    // Defaults live once per machine: point the store at an empty directory so
    // a developer's real capture cannot change what this test writes.
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    // The CLI runs from the project root and rule `src` is relative to it.
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: FakeStudio\n").expect("rovue.yaml");

    // Small project: one service folder + one Part instance with meta.yaml + a
    // .luau script (init.luau).
    let thing_dir = project
        .path()
        .join("src")
        .join("ReplicatedStorage")
        .join("Thing");
    std::fs::create_dir_all(&thing_dir).expect("thing dir");
    std::fs::write(
        thing_dir.join("meta.yaml"),
        "ClassName: Part\nProperties:\n  Color: \"#ff0000\"\n",
    )
    .expect("meta.yaml");
    std::fs::write(thing_dir.join("init.luau"), "print(\"hello\")\n").expect("init.luau");

    let config = RovueConfig::default_project(Some("FakeStudio"));

    let (port, handle) = boot_server(config, project.path()).await;

    // 1. WS connect + handshake exactly as the plugin sends it.
    let mut socket = connect(port).await;
    let handshake = next_payload(&mut socket).await;
    assert_eq!(handshake.action, SyncAction::SyncHandshake);
    assert_eq!(handshake.protocol_version, CURRENT_PROTOCOL_VERSION);
    say_hello(&mut socket).await;

    // 2. Initial snapshot delivered for the small project.
    //    Drain until the socket goes idle (all initial frames travel synchronously
    //    on connect; a generous bound keeps this test-level, not byte-level).
    let mut initial: Vec<SyncPayload> = Vec::new();
    while let Ok(Some(Ok(message))) =
        tokio::time::timeout(Duration::from_millis(500), socket.next()).await
    {
        if let Message::Text(text) = message {
            if let Ok(payload) = serde_json::from_str::<SyncPayload>(&text) {
                initial.push(payload);
            }
        }
    }

    let create_paths: HashSet<String> = initial
        .iter()
        .filter(|p| p.action == SyncAction::CreateInstance)
        .filter_map(|p| {
            p.data
                .get("path")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .collect();

    assert!(
        create_paths.contains("ReplicatedStorage/Thing"),
        "initial snapshot must include the Part:\n{create_paths:?}\nframes: {initial:#?}"
    );
    assert!(
        create_paths.contains("ReplicatedStorage"),
        "initial snapshot must include the service folder:\n{create_paths:?}"
    );

    // Script carried alongside the instance.
    assert!(
        initial.iter().any(|p| {
            p.action == SyncAction::UpdateScript
                && p.data.get("path").and_then(|v| v.as_str()) == Some("ReplicatedStorage/Thing")
                && p.data
                    .get("content")
                    .and_then(|v| v.as_str())
                    .map(|c| c.contains("hello"))
                    .unwrap_or(false)
        }),
        "the .luau script must be part of the initial sync"
    );

    // 3. ONE inbound mutation (STUDIO -> disk): create an instance.
    send_studio(
        &mut socket,
        SyncAction::CreateInstance,
        json!({
            "path": "ReplicatedStorage/Mutant",
            "ClassName": "Part",
            "Properties": { "Color": "#00ff00", "Anchored": true },
            "Attributes": {},
            "Tags": []
        }),
    )
    .await;

    let mutant_dir = project
        .path()
        .join("src")
        .join("ReplicatedStorage")
        .join("Mutant");
    let mutant_meta_path = mutant_dir.join("meta.yaml");
    let _content = wait_for_file(&mutant_meta_path, |content| {
        content.contains("ClassName: Part") && content.contains("Anchored")
    })
    .await;
    assert!(
        mutant_meta_path.exists(),
        "create must materialise the directory + meta.yaml"
    );
    let meta = MetaFile::load_from_file(&mutant_meta_path).expect("readable meta.yaml");
    assert_eq!(meta.class_name, "Part");
    assert_eq!(
        meta.properties.get("Anchored").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        meta.properties.get("Color").and_then(|v| v.as_str()),
        Some("#00FF00")
    );

    // Error path that keeps the session alive: a dir whose meta.yaml does not
    // parse makes handle_incoming_payload fail, and the server replies
    // status:"error" instead of dropping the connection.
    let broken_dir = project
        .path()
        .join("src")
        .join("ReplicatedStorage")
        .join("Broken");
    std::fs::create_dir_all(&broken_dir).expect("broken dir");
    std::fs::write(
        broken_dir.join("meta.yaml"),
        "ClassName: Part\nUnknownKey: true\n",
    )
    .expect("broken meta");
    send_studio(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "ReplicatedStorage/Broken",
            "ClassName": "Part",
            "Properties": { "Anchored": true },
        }),
    )
    .await;
    let err_ack = next_payload(&mut socket).await;
    assert_eq!(err_ack.action, SyncAction::Ack);
    assert_eq!(
        err_ack.data.get("status").and_then(|v| v.as_str()),
        Some("error"),
        "a bad meta.yaml must surface as an error ack: {err_ack:?}"
    );

    // Prove the session survived the error by applying a subsequent mutation.
    send_studio(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "ReplicatedStorage/Mutant",
            "ClassName": "Part",
            "Properties": { "Anchored": false },
        }),
    )
    .await;
    let mutant_meta = wait_for_file(&mutant_meta_path, |content| {
        content.contains("Anchored: false")
    })
    .await;
    assert!(mutant_meta.contains("Anchored: false"), "{mutant_meta}");

    // 4. High-value mutation: rename / move (Studio -> disk).
    send_studio(
        &mut socket,
        SyncAction::RenameInstance,
        json!({
            "oldPath": "ReplicatedStorage/Mutant",
            "newPath": "ReplicatedStorage/Moved",
            "newName": "Moved",
        }),
    )
    .await;
    let moved_dir = project
        .path()
        .join("src")
        .join("ReplicatedStorage")
        .join("Moved");
    let moved_meta = moved_dir.join("meta.yaml");
    wait_for_file(&moved_meta, |content| content.contains("ClassName: Part")).await;
    assert!(moved_meta.exists(), "rename must move the instance on disk");
    assert!(
        wait_for_absent(&mutant_dir).await,
        "the old directory must be gone after a move"
    );

    // Clean shutdown: close the socket, stop the server, drop temp dirs.
    let _ = socket.close(None).await;
    handle.abort();
    drop(project);
}
