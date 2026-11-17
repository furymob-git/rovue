//! A Studio change inside a packed model must land in the pack file, not in a
//! `meta.yaml` beside it.
//!
//! Splitting one `pack.rbxm` into `Tool/meta.yaml` + `Tool/Grip/` would make the
//! next parse see a plain folder and the model file an ignored leftover. The
//! live path therefore has to update the file in place, including instances
//! that live below the folder root.

use futures_util::SinkExt;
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
        transaction_id: format!("packed-{:?}-{}", action, std::process::id()),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(serde_json::to_string(&payload).unwrap()))
        .await
        .expect("payload sent");
}

#[tokio::test]
async fn a_live_studio_update_rewrites_the_pack_file() {
    let project = tempfile::tempdir().expect("temp dir");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: PackedLive\n").expect("rovue.yaml");

    let model_dir = project.path().join("src/Workspace/Tool");
    std::fs::create_dir_all(&model_dir).expect("model dir");
    let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
    let mut tool = InstanceBuilder::new("Part").with_name("Tool");
    tool.add_child(InstanceBuilder::new("Part").with_name("Grip"));
    dom.insert(dom.root_ref(), tool);
    let roots = dom.root().children().to_vec();
    model_file::write_dom(&mut dom, &roots, &model_dir.join("pack.rbxm")).expect("pack");

    let port = free_port();
    let config = RovueConfig::default_project(Some("PackedLive"));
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
    // The initial push is irrelevant here; hello registers the client for the
    // broadcasts that follow.
    send_studio(
        &mut socket,
        SyncAction::ClientHello,
        json!({ "placeId": 0, "jobId": "" }),
    )
    .await;

    send_studio(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "Workspace/Tool",
            "ClassName": "Part",
            "Properties": { "Anchored": false, "Size": "4, 1, 2" },
        }),
    )
    .await;

    let file = model_dir.join("pack.rbxm");
    let mut updated = None;
    for _ in 0..200 {
        if let Ok(packed) = PackedModel::read(&model_dir, file.clone(), ModelFormat::Rbxm) {
            if packed
                .dom
                .get_by_ref(packed.root_ref)
                .and_then(|instance| instance.properties.get(&rbx_dom_weak::ustr("Anchored")))
                == Some(&Variant::Bool(false))
            {
                updated = Some(packed);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let packed = updated.expect("the live update reached the pack file");

    let root = packed.dom.get_by_ref(packed.root_ref).expect("root");
    assert_eq!(root.class, "Part");
    assert_eq!(root.name, "Tool", "the folder still names the instance");
    assert_eq!(
        root.children().len(),
        1,
        "the packed subtree was not split apart"
    );
    assert!(
        !model_dir.join("meta.yaml").exists(),
        "the ordinary writer must not create a sibling meta.yaml"
    );

    let _ = socket.close(None).await;
}
