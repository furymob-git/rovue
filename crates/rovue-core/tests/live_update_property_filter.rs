//! A live `UPDATE_PROPERTY` describes everything Studio holds, computed members
//! included. Only what a project can own may reach the disk: derived values
//! (`Mass`, `ExtentsSize`, `AssemblyRootPart`) and lossy aliases (`Position`,
//! `Rotation`) are dropped, and a default-valued property (`Archivable: true`)
//! leaves no key behind.
//!
//! One test per process: the write path resolves the rule's `src` against the
//! process's working directory, so the test stands in its project.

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
        transaction_id: format!("filter-{:?}-{}", action, std::process::id()),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(serde_json::to_string(&payload).unwrap()))
        .await
        .expect("payload sent");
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
async fn a_live_update_writes_only_properties_a_project_can_own() {
    let project = tempfile::tempdir().expect("temp dir");
    // A real capture would change which values count as defaults; keep the
    // machine store out of the test.
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: LiveFilter\n").expect("rovue.yaml");
    std::fs::create_dir_all(project.path().join("src")).expect("src");

    let port = free_port();
    let config = RovueConfig::default_project(Some("LiveFilter"));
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
            "path": "Workspace/Filtered",
            "ClassName": "Part",
            "Properties": {
                // Derived from the assembly: never project content.
                "Mass": 8.4,
                "ExtentsSize": "2, 3, 4",
                "AssemblyMass": "inf",
                "CurrentPhysicalProperties": "0.35, 0.48, 0.2, 1, 1, 0.25",
                // Lossy views of CFrame.
                "Position": "0, 5, 0",
                "Rotation": "0, 0, 0",
                // The ownership bit's default, which must leave no key.
                "Archivable": true,
                // Values the project really owns.
                "CFrame": "0, 5, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1",
                "Size": "4, 1, 2",
            },
        }),
    )
    .await;

    let meta_path = project
        .path()
        .join("src")
        .join("Workspace")
        .join("Filtered")
        .join("meta.yaml");
    let meta = wait_for_file(&meta_path, |content| content.contains("Size")).await;

    assert!(
        meta.contains("Size"),
        "an owned value must be written:\n{meta}"
    );
    assert!(
        meta.contains("CFrame"),
        "the canonical transform must be written:\n{meta}"
    );
    for derived in [
        "Mass",
        "ExtentsSize",
        "AssemblyMass",
        "CurrentPhysicalProperties",
        "Position",
        "Rotation",
        "Archivable",
    ] {
        assert!(
            !meta.contains(derived),
            "`{derived}` must never reach the disk:\n{meta}"
        );
    }

    let _ = socket.close(None).await;
}
