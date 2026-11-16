//! `rovue pack` while `rovue serve` is running.
//!
//! Packing writes the file and then deletes `meta.yaml`, scripts and child
//! directories. Every one of those deletions maps to an instance that still
//! exists — inside the file now — so forwarding them would erase the tree in
//! Studio. The file itself must be pushed as the instance.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::protocol::{SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION};
use rovue_core::server::RovueServer;
use serde_json::json;
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rovue")
}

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

async fn send_studio(socket: &mut Socket, action: SyncAction, data: serde_json::Value) {
    let payload = SyncPayload {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        transaction_id: format!("packing-{:?}-{}", action, std::process::id()),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(serde_json::to_string(&payload).unwrap()))
        .await
        .expect("payload sent");
}

/// Collect frames until the socket stays quiet for `quiet`.
async fn collect(socket: &mut Socket, quiet: Duration) -> Vec<SyncPayload> {
    let mut frames = Vec::new();
    loop {
        match tokio::time::timeout(quiet, socket.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                frames.push(serde_json::from_str(&text).expect("a decodable payload"));
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(_)) | None) => return frames,
            Err(_) => return frames,
        }
    }
}

#[tokio::test]
async fn packing_while_serving_does_not_delete_the_instance() {
    let project = tempfile::tempdir().expect("temp dir");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: PackWhileLive\n").expect("rovue.yaml");
    std::fs::create_dir_all(project.path().join("src/Workspace/Tool/Grip")).expect("tree");
    std::fs::write(
        project.path().join("src/Workspace/Tool/meta.yaml"),
        "ClassName: Part\n",
    )
    .expect("meta");
    std::fs::write(
        project.path().join("src/Workspace/Tool/Grip/meta.yaml"),
        "ClassName: Part\n",
    )
    .expect("child meta");

    let port = free_port();
    let config = RovueConfig::default_project(Some("PackWhileLive"));
    let server = RovueServer::new(
        config,
        "127.0.0.1",
        port,
        Path::new("src"),
        None,
        false,
        false,
        false,
    );
    tokio::spawn(async move {
        let _ = server.run().await;
    });

    let mut socket = connect(port).await;
    send_studio(
        &mut socket,
        SyncAction::ClientHello,
        json!({ "placeId": 0, "jobId": "" }),
    )
    .await;
    // The initial push is not what this test is about.
    let _ = collect(&mut socket, Duration::from_millis(300)).await;

    let output = Command::new(bin())
        .current_dir(project.path())
        .args(["--json", "pack", "src/Workspace/Tool"])
        .output()
        .expect("pack runs");
    assert!(
        output.status.success(),
        "pack failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let frames = collect(&mut socket, Duration::from_millis(2000)).await;
    let removals: Vec<&str> = frames
        .iter()
        .filter(|frame| frame.action == SyncAction::RemoveInstance)
        .filter_map(|frame| frame.data.get("path").and_then(|value| value.as_str()))
        .collect();
    assert!(
        removals.is_empty(),
        "deleting the unpacked files must not delete the instance: {removals:?}\n{frames:#?}"
    );
    assert!(
        frames.iter().any(|frame| {
            frame.action == SyncAction::CreateInstance
                && frame.data.get("path").and_then(|value| value.as_str()) == Some("Workspace/Tool")
        }),
        "the pack file is pushed as the instance: {frames:#?}"
    );

    assert!(project
        .path()
        .join("src/Workspace/Tool/pack.rbxm")
        .is_file());
    assert!(!project.path().join("src/Workspace/Tool/meta.yaml").exists());

    let _ = socket.close(None).await;
}
