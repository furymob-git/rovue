//! The same rule as `defaults_are_not_written`, on the live path.
//!
//! A pull goes through the snapshot writer, but a session writes as it goes: a
//! property change arrives, and the file has to gain a value that is not the
//! default and lose one that came back to it. That is what these tests drive —
//! the real server over a websocket, exactly like the plugin, then they read
//! `meta.yaml` off disk.
//!
//! One test per process: the capture is read through a process-wide lookup.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::defaults::DefaultRegistry;
use rovue_core::protocol::{SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION};
use rovue_core::server::RovueServer;
use rovue_core::yaml::MetaFile;
use serde_json::json;
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(10);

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

async fn send_studio(socket: &mut Socket, action: SyncAction, data: serde_json::Value) {
    let payload = SyncPayload {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        transaction_id: format!("live-{:?}", action),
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

/// Polls until the file matches, because the write happens on the server's own
/// task. Returns the final file content so a failing assertion can show it.
async fn wait_for(meta_path: &Path, predicate: impl Fn(&str) -> bool) -> String {
    for _ in 0..200 {
        if let Ok(content) = std::fs::read_to_string(meta_path) {
            if predicate(&content) {
                return content;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    std::fs::read_to_string(meta_path).unwrap_or_else(|error| format!("<unreadable: {error}>"))
}

#[tokio::test]
async fn a_live_change_leaves_a_default_out_and_drops_one_that_came_back() {
    let project = tempfile::tempdir().expect("temp dir");
    // Rule paths are relative to the project root and the CLI runs from there,
    // so the process stands in the project — that is what makes the write path
    // resolve `src/ReplicatedStorage` the way a real session does.
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: Live\n").expect("rovue.yaml");

    let instance_dir = project
        .path()
        .join("src")
        .join("ReplicatedStorage")
        .join("Thing");
    std::fs::create_dir_all(&instance_dir).expect("instance dir");
    let meta_path = instance_dir.join("meta.yaml");
    std::fs::write(
        &meta_path,
        "ClassName: Part\nProperties:\n  Color: \"#111111\"\n  Anchored: true\n",
    )
    .expect("meta.yaml");

    // The engine's own values, as the plugin would have captured them.
    let mut registry = DefaultRegistry::with_origin(None, None);
    registry.insert("Part", "Color", json!("#A3A2A5"));
    registry.insert("Part", "Anchored", json!(false));
    let capture = project.path().join("defaults.json");
    registry.save(&capture).expect("capture written");
    std::env::set_var("ROVUE_DEFAULTS", &capture);

    let port = free_port();
    let config = RovueConfig::default_project(Some("Live"));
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
    assert_eq!(
        next_payload(&mut socket).await.action,
        SyncAction::SyncHandshake
    );
    say_hello(&mut socket).await;

    // Studio reports a value that is exactly what a fresh instance holds.
    send_studio(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "ReplicatedStorage/Thing",
            "ClassName": "Part",
            // `Color` is the captured default, so it is not a value to write.
            "Properties": { "Color": "#A3A2A5" },
        }),
    )
    .await;
    let content = wait_for(&meta_path, |content| !content.contains("Color")).await;
    assert!(
        !content.contains("Color"),
        "a value equal to the engine default must leave the file:\n{content}"
    );
    let meta = MetaFile::load_from_file(&meta_path).expect("readable meta.yaml");
    assert_eq!(
        meta.properties
            .get("Anchored")
            .and_then(|value| value.as_bool()),
        Some(true),
        "an unrelated non-default value must not be touched"
    );

    // A real choice lands, and a property that came back to its default leaves
    // the file because the plugin named it — no capture needed for that half.
    send_studio(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "ReplicatedStorage/Thing",
            "ClassName": "Part",
            "Properties": { "Size": "2, 2, 2" },
            "ResetProperties": ["Anchored"],
        }),
    )
    .await;
    let content = wait_for(&meta_path, |content| {
        content.contains("Size") && !content.contains("Anchored")
    })
    .await;
    assert!(
        content.contains("Size"),
        "a value somebody chose belongs in the file:\n{content}"
    );
    assert!(
        !content.contains("Anchored"),
        "a property that came back to its default must leave the file:\n{content}"
    );

    // The instance itself is still described, and the file is parseable.
    let meta = MetaFile::load_from_file(&meta_path).expect("readable meta.yaml");
    assert_eq!(meta.class_name, "Part");
    assert_eq!(meta.properties.len(), 1, "only `Size` is left: {meta:?}");
}
