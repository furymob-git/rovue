//! Replacing a pack file outside Rovue (`git checkout`, a model exporter, a
//! second terminal) must reach Studio.
//!
//! The watcher cannot use the ordinary file mapper for `pack.rbxm`: the file is
//! one instance, not a `pack` instance, and its children only exist inside it.
//! This drives the real server and asserts the decoded tree is broadcast
//! parent-first, with the file's new values.

use futures_util::{SinkExt, StreamExt};
use rbx_dom_weak::types::Variant;
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use rovue_core::config::{ModelFormat, RovueConfig};
use rovue_core::model_file::{self, PackedModel};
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
        transaction_id: format!("packed-broadcast-{:?}-{}", action, std::process::id()),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(serde_json::to_string(&payload).unwrap()))
        .await
        .expect("payload sent");
}

/// Drop everything already queued (the initial disk push) so the assertions
/// below only see the broadcast caused by the external write.
async fn drain(socket: &mut Socket) {
    while tokio::time::timeout(Duration::from_millis(300), socket.next())
        .await
        .is_ok()
    {}
}

#[tokio::test]
async fn replacing_a_pack_file_pushes_its_tree_to_studio() {
    let project = tempfile::tempdir().expect("temp dir");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: PackedBroadcast\n")
        .expect("rovue.yaml");

    let model_dir = project.path().join("src/Workspace/Tool");
    std::fs::create_dir_all(&model_dir).expect("model dir");
    let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
    let mut tool = InstanceBuilder::new("Part").with_name("Tool");
    tool.add_child(InstanceBuilder::new("Part").with_name("Grip"));
    dom.insert(dom.root_ref(), tool);
    let roots = dom.root().children().to_vec();
    let file = model_dir.join("pack.rbxm");
    model_file::write_dom(&mut dom, &roots, &file).expect("pack");

    let port = free_port();
    let config = RovueConfig::default_project(Some("PackedBroadcast"));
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
    drain(&mut socket).await;

    // A different tool rewrites the model: same instances, new value.
    let mut packed = PackedModel::read(&model_dir, file.clone(), ModelFormat::Rbxm).expect("read");
    packed
        .dom
        .get_by_ref_mut(packed.root_ref)
        .expect("root")
        .properties
        .insert(rbx_dom_weak::ustr("Anchored"), Variant::Bool(false));
    let roots = packed.dom.root().children().to_vec();
    model_file::write_dom(&mut packed.dom, &roots, &file).expect("rewrite");

    let mut order: Vec<String> = Vec::new();
    let mut saw_update = false;
    while order.len() < 2 || !saw_update {
        let payload = next_payload(&mut socket).await;
        if payload.action != SyncAction::CreateInstance {
            continue;
        }
        let path = payload
            .data
            .get("path")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        assert!(
            !path.ends_with("/pack") && path != "pack",
            "the file must not become a `pack` instance: {path}"
        );
        if path == "Workspace/Tool" {
            saw_update = payload
                .data
                .get("Properties")
                .and_then(|properties| properties.get("Anchored"))
                == Some(&json!(false));
        }
        order.push(path);
    }

    assert_eq!(
        order.first().map(String::as_str),
        Some("Workspace/Tool"),
        "the parent must arrive before its children: {order:?}"
    );
    assert!(
        order.contains(&"Workspace/Tool/Grip".to_string()),
        "the subtree comes from the file: {order:?}"
    );
    assert!(saw_update, "the file's new value reaches Studio");

    let _ = socket.close(None).await;
}
