//! A move in Studio has to arrive as a move.
//!
//! Reparenting an instance makes Studio report three things at once — the parent
//! change, plus the removal and the addition a reparent is — and the batch that
//! carries them has no order. Whichever of them wins, the instance has to stay
//! whole: one directory at the new path, holding its description *and* its
//! script, and nothing left behind at the old one. These tests drive the real
//! server over a websocket the way the plugin does, then read the disk.
//!
//! One test per process: the write path resolves a rule's `src` against the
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

fn put(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().expect("a parent directory")).expect("directory");
    std::fs::write(path, content).expect("file written");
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
        transaction_id: format!("move-{:?}-{}", action, std::process::id()),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(serde_json::to_string(&payload).unwrap()))
        .await
        .expect("payload sent");
}

/// Polls until the file matches, because the write happens on the server's own
/// task. Returns the final content so a failing assertion can show it.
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
    false
}

#[tokio::test]
async fn a_move_carries_the_whole_instance_to_its_new_path() {
    let project = tempfile::tempdir().expect("temp dir");
    // Defaults live once per machine: point the store at an empty directory so
    // a developer's real capture cannot change what this test writes.
    std::env::remove_var("ROVUE_DEFAULTS");
    std::env::set_var("ROVUE_DEFAULTS_DIR", project.path().join("defaults-store"));
    // The CLI runs from the project root and a rule's `src` is relative to it,
    // so the process stands in the project for the paths to resolve the way a
    // real session does.
    std::env::set_current_dir(project.path()).expect("enter the project");
    std::fs::write(project.path().join("rovue.yaml"), "name: Moves\n").expect("rovue.yaml");

    // `A.Thing` is a script with a description of its own: what a move has to
    // bring along in one piece.
    let old_dir = project.path().join("src/Workspace/A/Thing");
    put(
        &project.path().join("src/Workspace/A/meta.yaml"),
        "ClassName: Folder\n",
    );
    put(
        &project.path().join("src/Workspace/B/meta.yaml"),
        "ClassName: Folder\n",
    );
    put(
        &old_dir.join("meta.yaml"),
        "ClassName: ModuleScript\nProperties:\n  Archivable: false\nAttributes:\n  Kind: core\nTags:\n  - Legacy\n",
    );
    put(&old_dir.join("init.luau"), "print(\"hello\")\n");

    let port = free_port();
    let config = RovueConfig::default_project(Some("Moves"));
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

    // What the plugin sends when the instance is dragged into another folder.
    send_studio(
        &mut socket,
        SyncAction::RenameInstance,
        json!({
            "oldPath": "Workspace/A/Thing",
            "newPath": "Workspace/B/Thing",
            "newName": "Thing",
        }),
    )
    .await;

    let new_dir = project.path().join("src/Workspace/B/Thing");
    let script = wait_for_file(&new_dir.join("init.luau"), |content| {
        content.contains("hello")
    })
    .await;
    assert_eq!(
        script.trim(),
        "print(\"hello\")",
        "the script has to travel with the instance"
    );

    let meta = std::fs::read_to_string(new_dir.join("meta.yaml"))
        .expect("the description moved with the instance");
    for expected in [
        "ClassName: ModuleScript",
        "Archivable",
        "Kind: core",
        "Legacy",
    ] {
        assert!(
            meta.contains(expected),
            "the moved copy lost `{expected}`:\n{meta}"
        );
    }
    assert!(
        wait_for_absent(&old_dir).await,
        "the old directory must not stay behind as a second copy: {}",
        old_dir.display()
    );

    // The session is still there afterwards: a property change lands.
    send_studio(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "Workspace/B/Thing",
            "ClassName": "ModuleScript",
            "Properties": { "Archivable": true },
        }),
    )
    .await;
    // `true` is the built-in engine default, so the key leaves the file rather
    // than restating what a fresh instance already holds. Wait for the key to
    // go, which also proves the update was applied.
    let meta = wait_for_file(&new_dir.join("meta.yaml"), |content| {
        !content.contains("Archivable")
    })
    .await;
    assert!(
        !meta.contains("Archivable"),
        "`Archivable: true` is the default and must be omitted:\n{meta}"
    );

    // The other order of the same batch: an addition writes the destination
    // first, and the rename that follows finds it already there. `fs::rename`
    // refuses that destination, so the two copies are merged instead — the
    // script comes from the old copy, and neither description loses a key.
    let merged_source = project.path().join("src/Workspace/C/Thing2");
    put(
        &merged_source.join("meta.yaml"),
        "ClassName: ModuleScript\nProperties:\n  Archivable: true\nAttributes:\n  Kind: core\n",
    );
    put(&merged_source.join("init.luau"), "print(2)\n");

    send_studio(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "Workspace/D/Thing2",
            "ClassName": "ModuleScript",
            "Properties": { "Archivable": false },
        }),
    )
    .await;
    let merged_destination = project.path().join("src/Workspace/D/Thing2");
    wait_for_file(&merged_destination.join("meta.yaml"), |content| {
        content.contains("Archivable: false")
    })
    .await;
    assert!(
        !merged_destination.join("init.luau").exists(),
        "an addition cannot carry a script's content — that is what the merge is for"
    );

    send_studio(
        &mut socket,
        SyncAction::RenameInstance,
        json!({
            "oldPath": "Workspace/C/Thing2",
            "newPath": "Workspace/D/Thing2",
        }),
    )
    .await;

    let script = wait_for_file(&merged_destination.join("init.luau"), |content| {
        content.contains('2')
    })
    .await;
    assert_eq!(
        script.trim(),
        "print(2)",
        "the script has to come along even when the destination exists"
    );
    let meta = wait_for_file(&merged_destination.join("meta.yaml"), |content| {
        content.contains("Kind: core")
    })
    .await;
    assert!(
        meta.contains("Archivable: false"),
        "the copy this session wrote wins for the keys it states:\n{meta}"
    );
    assert!(
        meta.contains("Kind: core"),
        "what only the old copy described must be kept:\n{meta}"
    );
    assert!(
        wait_for_absent(&merged_source).await,
        "the old directory must not stay behind after a merge: {}",
        merged_source.display()
    );

    // In and out of the project. `Sandbox` is a top-level instance no rule
    // owns, so a copy there is outside the project entirely.
    let outside = project.path().join("src/Sandbox/Thing3");
    put(&outside.join("meta.yaml"), "ClassName: ModuleScript\n");
    put(&outside.join("init.luau"), "print(3)\n");

    send_studio(
        &mut socket,
        SyncAction::RenameInstance,
        json!({
            "oldPath": "Sandbox/Thing3",
            "newPath": "Workspace/Thing3",
        }),
    )
    .await;
    let inside = project.path().join("src/Workspace/Thing3");
    let script = wait_for_file(&inside.join("init.luau"), |content| content.contains('3')).await;
    assert_eq!(
        script.trim(),
        "print(3)",
        "a move into the project has to bring the copy with it \
         (before this, only the old side was judged and the payload was dropped)"
    );
    assert!(
        wait_for_absent(&outside).await,
        "the copy outside the project must not stay behind: {}",
        outside.display()
    );

    // Moving it back out: the destination belongs to no rule, so the disk copy
    // goes rather than following the instance to a mirrored path nobody owns.
    send_studio(
        &mut socket,
        SyncAction::RenameInstance,
        json!({
            "oldPath": "Workspace/Thing3",
            "newPath": "Sandbox/Thing3",
        }),
    )
    .await;

    // Payloads from one connection are applied in order, so a change that
    // provably lands afterwards says the move has been dealt with too.
    send_studio(
        &mut socket,
        SyncAction::UpdateProperty,
        json!({
            "path": "Workspace/B/Thing",
            "ClassName": "ModuleScript",
            "Properties": { "Archivable": false },
        }),
    )
    .await;
    wait_for_file(&new_dir.join("meta.yaml"), |content| {
        content.contains("Archivable: false")
    })
    .await;

    assert!(
        wait_for_absent(&inside).await,
        "a move out of the project removes the disk copy: {}",
        inside.display()
    );
    assert!(
        !outside.exists(),
        "a move out of the project must not invent a path no rule owns: {}",
        outside.display()
    );
}
