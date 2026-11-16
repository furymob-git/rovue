//! What a freshly connected Studio session is allowed to do.
//!
//! A connection is not a conflict answer. The server used to push the whole disk
//! tree on every handshake, before Studio had a chance to send its snapshot.
//! With `priority: ask` that wrote the disk over Studio and then asked the modal
//! about a tree that no longer existed, so instances the push had just created
//! were reported as "only on disk" every time.
//!
//! This test drives the real server over the real protocol and asserts the
//! policy for each mode:
//!
//! * `bidirectional` + `ask`  -> nothing until the modal answers;
//! * `bidirectional` + `disk` -> disk is pushed;
//! * `bidirectional` + `studio` -> Studio is asked for its tree and wins;
//! * `toStudio` -> disk is pushed;
//! * `toDisk` -> Studio is asked for its tree;
//! * `manual` -> nothing;
//! * a headless run (the server a forced command starts) -> nothing, the
//!   command decides;
//! * `serve --no-reconcile` -> with no modal possible, `ask` falls back to the
//!   disk instead of doing nothing.
//!
//! The modes share one project and one working directory, so they run in one
//! test, sequentially.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::{PriorityOption, RovueConfig, SyncMode};
use rovue_core::protocol::{SyncAction, SyncPayload};
use rovue_core::server::RovueServer;
use serde_json::{json, Value};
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

async fn read_handshake(socket: &mut Socket) -> Value {
    let payload = next_payload(socket).await;
    assert_eq!(
        payload.action,
        SyncAction::SyncHandshake,
        "the first frame is the handshake, got: {payload:?}"
    );
    payload.data
}

/// Collects every frame that arrives within the window.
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

async fn boot_server(
    config: RovueConfig,
    reconcile: bool,
    headless: bool,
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
            reconcile,
        )
        .with_headless(headless);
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

fn base_config(mode: SyncMode, priority: PriorityOption) -> RovueConfig {
    let mut config = RovueConfig::default_project(Some("ConnectPolicy"));
    config.mode = mode;
    config.priority = priority;
    config.reconcile = true;
    config
}

fn actions(frames: &[SyncPayload]) -> Vec<String> {
    frames
        .iter()
        .map(|frame| format!("{:?}", frame.action))
        .collect()
}

fn find(frames: &[SyncPayload], action: SyncAction) -> Option<&SyncPayload> {
    frames.iter().find(|frame| frame.action == action)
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
async fn a_connection_honours_the_project_policy() {
    let project = tempfile::tempdir().expect("temp dir");
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: ConnectPolicy\n").expect("rovue.yaml");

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

    // ---- `bidirectional` + `ask`: the modal decides, so nothing is written. ----
    {
        let (port, handle) = boot_server(
            base_config(SyncMode::Bidirectional, PriorityOption::Ask),
            true,
            false,
        )
        .await;
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let handshake = read_handshake(&mut socket).await;
        assert_eq!(
            handshake.get("reconcile").and_then(Value::as_bool),
            Some(true),
            "an ask project must offer the modal: {handshake:?}"
        );

        let frames = drain(&mut socket, Duration::from_millis(300)).await;
        assert!(
            find(&frames, SyncAction::CreateInstance).is_none(),
            "the disk must not be pushed before the modal answers: {:#?}",
            actions(&frames)
        );
        assert!(
            find(&frames, SyncAction::RequestSnapshot).is_none(),
            "the plugin volunteers its snapshot for an ask project, so the server must not ask twice: {:#?}",
            actions(&frames)
        );

        // An empty Studio tree says every disk instance is only on disk. The
        // answer is a report, not a silent push.
        send_studio(
            &mut socket,
            SyncAction::StudioSnapshot,
            json!({ "instances": [], "chunkIndex": 1, "totalChunks": 1 }),
        )
        .await;
        let frames = drain(&mut socket, Duration::from_millis(600)).await;
        let report = find(&frames, SyncAction::SyncDiffReport)
            .unwrap_or_else(|| panic!("expected a diff report, got: {:#?}", actions(&frames)));
        let diffs = report
            .data
            .get("diffs")
            .and_then(Value::as_array)
            .expect("diffs array");
        assert!(
            diffs.iter().any(|diff| {
                diff.get("path").and_then(Value::as_str) == Some(DISK_INSTANCE)
                    && diff.get("diffType").and_then(Value::as_str) == Some("ADDED_ON_DISK")
            }),
            "the disk-only instance belongs in the report: {diffs:#?}"
        );
        assert!(
            find(&frames, SyncAction::CreateInstance).is_none(),
            "reporting a difference must not create it behind the modal: {:#?}",
            actions(&frames)
        );
        handle.abort();
    }

    // ---- `bidirectional` + `disk`: the disk wins immediately. ----
    {
        let (port, handle) = boot_server(
            base_config(SyncMode::Bidirectional, PriorityOption::Disk),
            true,
            false,
        )
        .await;
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let handshake = read_handshake(&mut socket).await;
        assert_eq!(
            handshake.get("reconcile").and_then(Value::as_bool),
            Some(false),
            "an automatic policy never opens the modal: {handshake:?}"
        );

        let frames = drain(&mut socket, Duration::from_millis(600)).await;
        let created: Vec<&str> = frames
            .iter()
            .filter(|frame| frame.action == SyncAction::CreateInstance)
            .filter_map(|frame| frame.data.get("path").and_then(Value::as_str))
            .collect();
        assert!(
            created.contains(&DISK_INSTANCE),
            "priority disk must push the disk tree on connect, got: {created:?}"
        );
        assert!(
            find(&frames, SyncAction::RequestSnapshot).is_none(),
            "a disk-to-studio push does not need a snapshot: {:#?}",
            actions(&frames)
        );
        handle.abort();
    }

    // ---- `bidirectional` + `studio`: Studio is asked for its tree and wins. ----
    {
        let (port, handle) = boot_server(
            base_config(SyncMode::Bidirectional, PriorityOption::Studio),
            true,
            false,
        )
        .await;
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let handshake = read_handshake(&mut socket).await;
        assert_eq!(
            handshake.get("reconcile").and_then(Value::as_bool),
            Some(false),
            "an automatic policy never opens the modal: {handshake:?}"
        );

        let frames = drain(&mut socket, Duration::from_millis(400)).await;
        assert!(
            find(&frames, SyncAction::RequestSnapshot).is_some(),
            "priority studio must ask for the current Studio tree: {:#?}",
            actions(&frames)
        );
        assert!(
            find(&frames, SyncAction::CreateInstance).is_none(),
            "priority studio must not push the disk first: {:#?}",
            actions(&frames)
        );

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
            "priority studio must write the Studio tree to disk, got: {meta}"
        );
        handle.abort();
    }

    // Reset disk for the remaining cases.
    std::fs::write(
        &meta_path,
        "ClassName: Part\nProperties:\n  Anchored: true\n",
    )
    .expect("reset meta.yaml");

    // ---- `toStudio`: the disk wins immediately. ----
    {
        let (port, handle) = boot_server(
            base_config(SyncMode::ToStudio, PriorityOption::Ask),
            true,
            false,
        )
        .await;
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let handshake = read_handshake(&mut socket).await;
        assert_eq!(
            handshake.get("reconcile").and_then(Value::as_bool),
            Some(false),
            "toStudio has nothing to reconcile: {handshake:?}"
        );

        let frames = drain(&mut socket, Duration::from_millis(600)).await;
        let created: Vec<&str> = frames
            .iter()
            .filter(|frame| frame.action == SyncAction::CreateInstance)
            .filter_map(|frame| frame.data.get("path").and_then(Value::as_str))
            .collect();
        assert!(
            created.contains(&DISK_INSTANCE),
            "toStudio must push the disk tree on connect, got: {created:?}"
        );
        assert!(
            find(&frames, SyncAction::RequestSnapshot).is_none(),
            "toStudio never needs Studio's tree: {:#?}",
            actions(&frames)
        );
        handle.abort();
    }

    // ---- `toDisk`: Studio's tree is asked for. ----
    {
        let (port, handle) = boot_server(
            base_config(SyncMode::ToDisk, PriorityOption::Ask),
            true,
            false,
        )
        .await;
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let handshake = read_handshake(&mut socket).await;
        assert_eq!(
            handshake.get("reconcile").and_then(Value::as_bool),
            Some(false),
            "toDisk has nothing to reconcile: {handshake:?}"
        );

        let frames = drain(&mut socket, Duration::from_millis(400)).await;
        assert!(
            find(&frames, SyncAction::RequestSnapshot).is_some(),
            "toDisk must ask for the current Studio tree: {:#?}",
            actions(&frames)
        );
        assert!(
            find(&frames, SyncAction::CreateInstance).is_none(),
            "toDisk must never push the disk: {:#?}",
            actions(&frames)
        );
        handle.abort();
    }

    // ---- `manual`: only an explicit transfer writes. ----
    {
        let (port, handle) = boot_server(
            base_config(SyncMode::Manual, PriorityOption::Ask),
            true,
            false,
        )
        .await;
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let handshake = read_handshake(&mut socket).await;
        assert_eq!(
            handshake.get("reconcile").and_then(Value::as_bool),
            Some(false),
            "manual never opens the modal: {handshake:?}"
        );

        let frames = drain(&mut socket, Duration::from_millis(400)).await;
        assert!(
            find(&frames, SyncAction::CreateInstance).is_none(),
            "manual must not sync on connect: {:#?}",
            actions(&frames)
        );
        assert!(
            find(&frames, SyncAction::RequestSnapshot).is_none(),
            "manual must not pull on connect: {:#?}",
            actions(&frames)
        );
        handle.abort();
    }

    // ---- A headless run (the server a forced command starts): the command
    // decides, so connect writes nothing. ----
    {
        let (port, handle) = boot_server(
            base_config(SyncMode::ToStudio, PriorityOption::Disk),
            false,
            true,
        )
        .await;
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let _ = read_handshake(&mut socket).await;

        let frames = drain(&mut socket, Duration::from_millis(400)).await;
        assert!(
            find(&frames, SyncAction::CreateInstance).is_none(),
            "a headless run must not push before its command: {:#?}",
            actions(&frames)
        );
        assert!(
            find(&frames, SyncAction::RequestSnapshot).is_none(),
            "a headless run must not pull before its command: {:#?}",
            actions(&frames)
        );
        handle.abort();
    }

    // ---- `serve --no-reconcile` is not a forced run: with no modal possible,
    // `ask` defaults to the disk. ----
    {
        let (port, handle) = boot_server(
            base_config(SyncMode::Bidirectional, PriorityOption::Ask),
            false,
            false,
        )
        .await;
        let mut socket = connect(port).await;
        say_hello(&mut socket).await;
        let handshake = read_handshake(&mut socket).await;
        assert_eq!(
            handshake.get("reconcile").and_then(Value::as_bool),
            Some(false),
            "the modal is disabled: {handshake:?}"
        );

        let frames = drain(&mut socket, Duration::from_millis(600)).await;
        let created: Vec<&str> = frames
            .iter()
            .filter(|frame| frame.action == SyncAction::CreateInstance)
            .filter_map(|frame| frame.data.get("path").and_then(Value::as_str))
            .collect();
        assert!(
            created.contains(&DISK_INSTANCE),
            "with no modal, ask falls back to the disk, got: {created:?}"
        );
        handle.abort();
    }

    drop(project);
}
