//! A class change is a replacement.
//!
//! Roblox cannot change an instance's `ClassName`, and the plugin's create path
//! reuses an existing instance. So a forced push whose snapshot shows a
//! different class must remove the old instance first, or "Keep Disk" would
//! report success while leaving Studio's class in place. Services are the
//! exception: the engine owns their class, and a disk folder named after one is
//! the rule container describing it.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::{PriorityOption, RovueConfig, SyncMode};
use rovue_core::protocol::{SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION};
use rovue_core::server::RovueServer;
use serde_json::{json, Value};
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(10);
const THING: &str = "ReplicatedStorage/Thing";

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

async fn send_studio(socket: &mut Socket, action: SyncAction, data: Value) {
    let payload = SyncPayload {
        protocol_version: CURRENT_PROTOCOL_VERSION,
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
        )
        // The forced command sends the transfer; connect must stay quiet.
        .with_headless(true);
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

fn path_of(payload: &SyncPayload) -> &str {
    payload
        .data
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
}

#[tokio::test]
async fn a_class_change_removes_the_old_instance_first() {
    let project = tempfile::tempdir().expect("temp dir");
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: ClassChange\n").expect("rovue.yaml");

    let thing_dir = project
        .path()
        .join("src")
        .join("ReplicatedStorage")
        .join("Thing");
    std::fs::create_dir_all(&thing_dir).expect("thing dir");
    std::fs::write(thing_dir.join("meta.yaml"), "ClassName: Part\n").expect("meta.yaml");

    let mut config = RovueConfig::default_project(Some("ClassChange"));
    config.mode = SyncMode::Manual;
    config.priority = PriorityOption::Ask;
    config.reconcile = false;
    let (port, handle) = boot_server(config).await;

    let mut socket = connect(port).await;
    let _ = next_payload(&mut socket).await; // handshake
    let _ = drain(&mut socket, Duration::from_millis(200)).await;

    send_studio(
        &mut socket,
        SyncAction::ForceOverwriteStudio,
        json!({ "choice": "KEEP_DISK" }),
    )
    .await;

    let request = next_payload(&mut socket).await;
    assert_eq!(
        request.action,
        SyncAction::RequestSnapshot,
        "a forced push asks for the current Studio tree: {request:?}"
    );

    // Studio holds the same path as a ModuleScript, plus a child. The disk says
    // Part, so the instance must be replaced, not updated in place. The service
    // itself is reported with a different class as well; that must be left
    // alone.
    send_studio(
        &mut socket,
        SyncAction::StudioSnapshot,
        json!({
            "instances": [
                {
                    "path": "ReplicatedStorage",
                    "ClassName": "ReplicatedStorage",
                    "Properties": {},
                    "Attributes": {},
                    "Tags": [],
                    "ScriptContent": null
                },
                {
                    "path": THING,
                    "ClassName": "ModuleScript",
                    "Properties": {},
                    "Attributes": {},
                    "Tags": [],
                    "ScriptContent": "return 1"
                },
                {
                    "path": "ReplicatedStorage/Thing/Child",
                    "ClassName": "Folder",
                    "Properties": {},
                    "Attributes": {},
                    "Tags": [],
                    "ScriptContent": null
                }
            ],
            "chunkIndex": 1,
            "totalChunks": 1
        }),
    )
    .await;

    let frames = drain(&mut socket, Duration::from_millis(800)).await;
    let remove_at = frames
        .iter()
        .position(|frame| frame.action == SyncAction::RemoveInstance && path_of(frame) == THING)
        .unwrap_or_else(|| {
            panic!(
                "a class mismatch must remove the old instance: {:#?}",
                frames
                    .iter()
                    .map(|frame| (frame.action.clone(), path_of(frame).to_string()))
                    .collect::<Vec<_>>()
            )
        });
    let create_at = frames
        .iter()
        .position(|frame| frame.action == SyncAction::CreateInstance && path_of(frame) == THING)
        .unwrap_or_else(|| panic!("the disk instance must be created"));
    assert!(
        remove_at < create_at,
        "the removal must precede the create: {frames:#?}"
    );
    assert_eq!(
        frames[create_at]
            .data
            .get("ClassName")
            .and_then(Value::as_str),
        Some("Part"),
        "the create carries the disk's class"
    );
    assert!(
        !frames
            .iter()
            .any(|frame| frame.action == SyncAction::RemoveInstance
                && path_of(frame) == "ReplicatedStorage"),
        "a service's class belongs to the engine and must never be replaced: {frames:#?}"
    );

    handle.abort();
    drop(project);
}
