//! The server must not send back what it just wrote to the disk.
//!
//! A push (Studio -> disk) rewrites the project's files. The server watches
//! that directory, so its own write comes back as a file change. If that change
//! is broadcast to Studio as if the user had made it, the push undoes itself:
//! Studio gets the old content back, and the transfer the user asked for is
//! silently undone.
//!
//! This test drives the real server with a fake Studio client and asserts that
//! a disk write made by the server produces no traffic back to Studio.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::protocol::{SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION};
use rovue_core::server::RovueServer;
use serde_json::json;
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const INSTANCE: &str = "ReplicatedStorage/Thing";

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

async fn send_studio(socket: &mut Socket, action: SyncAction, data: serde_json::Value) {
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
            true, // verbose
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

#[tokio::test]
async fn the_servers_own_disk_write_never_comes_back_to_studio() {
    let project = tempfile::tempdir().expect("temp dir");
    // Defaults live once per machine: point the store at an empty directory so
    // a developer's real capture cannot change what this test writes.
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    // The server resolves its watch directory against the working directory.
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: Echo\n").expect("rovue.yaml");

    let service_dir = project.path().join("src").join("ReplicatedStorage");
    let thing_dir = service_dir.join("Thing");
    let other_dir = service_dir.join("Other");
    let ghost_dir = service_dir.join("Ghost");
    std::fs::create_dir_all(&thing_dir).expect("thing dir");
    std::fs::create_dir_all(&other_dir).expect("other dir");
    std::fs::create_dir_all(&ghost_dir).expect("ghost dir");
    let meta_path = thing_dir.join("meta.yaml");
    std::fs::write(
        &meta_path,
        "ClassName: Part\nProperties:\n  Anchored: true\n",
    )
    .expect("meta.yaml");
    std::fs::write(
        other_dir.join("meta.yaml"),
        "ClassName: Folder\nProperties: {}\n",
    )
    .expect("other meta.yaml");
    // A disk instance Studio has never heard of. A push has to remove it from
    // the disk -- and must not report that removal back to Studio.
    std::fs::write(
        ghost_dir.join("meta.yaml"),
        "ClassName: Part\nProperties: {}\n",
    )
    .expect("ghost meta.yaml");

    let config = RovueConfig::default_project(Some("Echo"));
    let (port, handle) = boot_server(config).await;

    let mut socket = connect(port).await;
    send_studio(
        &mut socket,
        SyncAction::ClientHello,
        json!({ "placeId": 0, "jobId": "" }),
    )
    .await;
    let _ = drain(&mut socket, Duration::from_millis(300)).await;

    // The studio reports a tree that contradicts the disk...
    let snapshot = json!({
        "instances": [{
            "path": INSTANCE,
            "ClassName": "Part",
            "Properties": { "Anchored": false },
            "Attributes": {},
            "Tags": [],
            "ScriptContent": null
        }, {
            "path": "ReplicatedStorage/Other",
            "ClassName": "Folder",
            "Properties": {},
            "Attributes": {},
            "Tags": [],
            "ScriptContent": null
        }],
        "chunkIndex": 1,
        "totalChunks": 1
    });
    send_studio(&mut socket, SyncAction::StudioSnapshot, snapshot.clone()).await;

    // ...and asks for the disk to be overwritten with it. That is what the
    // plugin's Push does: Studio wins, so the disk is rewritten.
    send_studio(
        &mut socket,
        SyncAction::ForceOverwriteDisk,
        json!({ "choice": "KEEP_STUDIO" }),
    )
    .await;

    // The server never reuses a snapshot it received earlier for a pull: it
    // asks Studio for the tree as it is now, because instances created since
    // that snapshot would otherwise look deleted.
    let frames = drain(&mut socket, Duration::from_millis(300)).await;
    assert!(
        frames
            .iter()
            .any(|frame| frame.action == SyncAction::RequestSnapshot),
        "a pull must ask Studio for a fresh snapshot, got: {frames:?}"
    );
    send_studio(&mut socket, SyncAction::StudioSnapshot, snapshot).await;

    // The disk now holds the studio's content.
    let written = wait_for_content(&meta_path, "Anchored: false").await;
    assert!(
        written.contains("Anchored: false"),
        "the server must write the studio's content to the disk, got: {written}"
    );

    // The instance Studio does not have is gone from the disk.
    let mut pruned = false;
    for _ in 0..100 {
        if !ghost_dir.exists() {
            pruned = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        pruned,
        "a push must remove the disk instances studio does not have"
    );

    // The write comes back through the watcher. It is the server's own write,
    // so it must not be sent to Studio as if the user had made it.
    let frames = drain(&mut socket, Duration::from_millis(1500)).await;
    let echoed: Vec<&str> = frames
        .iter()
        .filter(|frame| {
            matches!(
                frame.action,
                SyncAction::CreateInstance
                    | SyncAction::UpdateProperty
                    | SyncAction::UpdateScript
                    | SyncAction::RemoveInstance
            )
        })
        .filter_map(|frame| frame.data.get("path").and_then(|value| value.as_str()))
        .collect();
    assert!(
        echoed.is_empty(),
        "the server must not send its own disk write back to studio, got: {echoed:?}\nframes: {frames:#?}"
    );

    handle.abort();
    drop(project);
}

async fn wait_for_content(path: &Path, needle: &str) -> String {
    for _ in 0..200 {
        if let Ok(content) = std::fs::read_to_string(path) {
            if content.contains(needle) {
                return content;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    std::fs::read_to_string(path).unwrap_or_else(|error| format!("<unreadable: {error}>"))
}
