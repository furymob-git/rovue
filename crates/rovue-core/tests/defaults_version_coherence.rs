//! Capture/engine version coherence, driven through the real server.
//!
//! A default belongs to an engine build. When the Studio that connects reports a
//! different generation than the capture the project holds, the capture must stop
//! being an oracle (never omit a value against it), and the server must ask once
//! for a fresh one. A matching capture then makes it trusted again.
//!
//! One test per process: the trust state is process-wide by design, so a second
//! test in this binary could not install a different capture.

use futures_util::{SinkExt, StreamExt};
use rovue_core::config::RovueConfig;
use rovue_core::defaults::{self, DefaultRegistry};
use rovue_core::protocol::{SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION};
use rovue_core::server::RovueServer;
use serde_json::json;
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(10);
const LIVE_ENGINE: &str = "0.741.19.7411056";
const STALE_ENGINE: &str = "0.700.1.100";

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

async fn payload_with_action(socket: &mut Socket, action: SyncAction) -> SyncPayload {
    for _ in 0..50 {
        let payload = next_payload(socket).await;
        if payload.action == action {
            return payload;
        }
    }
    panic!("no {action:?} arrived");
}

async fn send(socket: &mut Socket, action: SyncAction, data: serde_json::Value) {
    let payload = SyncPayload {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        transaction_id: format!("coherence-{action:?}"),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(serde_json::to_string(&payload).unwrap()))
        .await
        .expect("payload sent");
}

async fn say_hello(socket: &mut Socket, engine_version: &str) {
    send(
        socket,
        SyncAction::ClientHello,
        json!({ "placeId": 0, "jobId": "", "engineVersion": engine_version }),
    )
    .await;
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

/// A close that has to *not* happen, used for the once-per-session guard.
async fn expect_no_action(socket: &mut Socket, unwanted: SyncAction) {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(100), socket.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                let payload: SyncPayload = serde_json::from_str(&text).expect("a payload");
                assert_ne!(
                    payload.action, unwanted,
                    "the server must ask for a fresh capture only once per session"
                );
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(error))) => panic!("socket failed: {error}"),
            Ok(None) => return,
            Err(_) => {}
        }
    }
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
async fn a_stale_capture_is_untrusted_and_replaced_by_a_matching_one() {
    let root = tempfile::tempdir().expect("temp dir");
    std::env::set_current_dir(root.path()).expect("enter the project");
    // Never touch the real per-user cache: this test writes and replaces the
    // machine capture, and Studio's absence means nothing would clean it up.
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", root.path().join("store"));
    std::fs::create_dir(root.path().join("src")).expect("src");
    std::fs::write(root.path().join("rovue.yaml"), "name: Coherence\n").expect("rovue.yaml");
    let watch_dir = root.path().join("src");

    // A capture from a different engine generation, holding a value we will ask
    // the live engine to report too.
    let mut stale = DefaultRegistry::with_origin(
        Some(STALE_ENGINE.to_string()),
        Some("rovue-plugin".to_string()),
    );
    stale.insert("Part", "Color", json!("#111111"));
    stale
        .save(&defaults::capture_path().expect("a machine store"))
        .expect("seed the stale capture");

    let port = free_port();
    serve(root.path(), &watch_dir, port).await;

    let mut socket = connect(port).await;

    // Contract for the plugin lane: the handshake names the protected
    // properties, pre-expanded over subclasses and limited to serialized ones.
    let handshake = next_payload(&mut socket).await;
    assert_eq!(handshake.action, SyncAction::SyncHandshake);
    let protected = &handshake.data["protectedProperties"];
    assert!(
        protected
            .as_object()
            .map(|classes| {
                classes.values().all(|properties| {
                    !properties
                        .as_array()
                        .is_some_and(|names| names.iter().any(|name| name == "Archivable"))
                })
            })
            .unwrap_or(true),
        "Archivable is a built-in default, not a protected row: {protected:?}"
    );

    // The live engine is generation 741, the capture is 700.
    say_hello(&mut socket, LIVE_ENGINE).await;
    let request = payload_with_action(&mut socket, SyncAction::DefaultsRequest).await;
    assert_eq!(
        request.data["reason"].as_str(),
        Some("version-mismatch"),
        "a mismatch must ask for a fresh capture: {request:?}"
    );

    // Guard: a repeated hello must not probe the classes again for the same
    // mismatch.
    say_hello(&mut socket, LIVE_ENGINE).await;
    expect_no_action(&mut socket, SyncAction::DefaultsRequest).await;

    // Safe mode: while the capture is untrusted it behaves like no capture, so a
    // value equal to the *stale* default must stay in the file.
    send(
        &mut socket,
        SyncAction::CreateInstance,
        json!({
            "path": "ReplicatedStorage/U",
            "ClassName": "Part",
            "Properties": { "Color": "#111111", "Archivable": true },
        }),
    )
    .await;
    let meta_path = watch_dir
        .join("ReplicatedStorage")
        .join("U")
        .join("meta.yaml");
    let untrusted = wait_for_file(&meta_path, |content| content.contains("Color")).await;
    assert!(
        untrusted.contains("Color"),
        "an untrusted capture must not omit a value:\n{untrusted}"
    );
    assert!(
        !untrusted.contains("Archivable"),
        "`Archivable: true` is a built-in default and needs no capture:\n{untrusted}"
    );

    // A capture from the connected engine replaces it and becomes trusted.
    send(
        &mut socket,
        SyncAction::DefaultsCapture,
        json!({
            "engineVersion": LIVE_ENGINE,
            "chunkIndex": 1,
            "totalChunks": 1,
            "classes": { "Part": { "Color": "#A3A2A5", "Archivable": true } },
        }),
    )
    .await;
    let capture_path = defaults::capture_path().expect("a machine store");
    let saved = wait_for_file(&capture_path, |content| content.contains(LIVE_ENGINE)).await;
    assert!(
        saved.contains(LIVE_ENGINE),
        "fresh capture not written:\n{saved}"
    );

    // Trusted again: a value equal to the fresh default leaves the file.
    send(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "ReplicatedStorage/U",
            "ClassName": "Part",
            "Properties": { "Color": "#A3A2A5" },
        }),
    )
    .await;
    let trusted = wait_for_file(&meta_path, |content| !content.contains("Color")).await;
    assert!(
        !trusted.contains("Color"),
        "a trusted capture must omit its default:\n{trusted}"
    );

    // A chosen `false` is a real value, so it is written first.
    send(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "ReplicatedStorage/U",
            "ClassName": "Part",
            "Properties": { "Size": "2, 2, 2", "Archivable": false },
        }),
    )
    .await;
    let chosen = wait_for_file(&meta_path, |content| content.contains("Archivable: false")).await;
    assert!(
        chosen.contains("Archivable: false"),
        "a chosen value must be written:\n{chosen}"
    );

    // Reset: the plugin watched `Archivable` return to its class default.
    // `true` is the engine default, so the key leaves the file, exactly like
    // any other default row.
    send(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "ReplicatedStorage/U",
            "ClassName": "Part",
            "Properties": {},
            "ResetProperties": ["Archivable"],
        }),
    )
    .await;
    let after_reset = wait_for_file(&meta_path, |content| {
        content.contains("Size") && !content.contains("Archivable")
    })
    .await;
    assert!(
        !after_reset.contains("Archivable"),
        "a reset to the built-in default must remove the key:\n{after_reset}"
    );

    let _ = socket.close(None).await;
}
