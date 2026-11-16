//! A forced transfer must resolve the directory it runs in exactly like
//! `rovue serve` does.
//!
//! `rovue push` started an ephemeral server with `--watch-dir <config.root>`.
//! From a workspace root there is no `rovue.yaml`, so the config fell back to
//! the default project: `src`, no tree rules. The ephemeral server then saw an
//! empty disk tree, treated every scoped Studio instance as "no longer on
//! disk", and removed the whole place — while the push reported success.
//!
//! This drives the real binary from a merged workspace root against a fake
//! Studio and asserts that both projects are mirrored (and that neither rule
//! root is removed).

use futures_util::{SinkExt, StreamExt};
use rovue_core::protocol::{SyncAction, SyncPayload, CURRENT_PROTOCOL_VERSION};
use serde_json::{json, Value};
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(20);

fn free_port() -> u16 {
    StdTcpListener::bind("127.0.0.1:0")
        .expect("probe bind")
        .local_addr()
        .expect("probe addr")
        .port()
}

async fn connect(port: u16) -> Socket {
    let url = format!("ws://127.0.0.1:{port}");
    for _ in 0..400 {
        if let Ok((socket, _)) = tokio_tungstenite::connect_async(&url).await {
            return socket;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the ephemeral server never accepted a connection on {url}");
}

async fn send_studio(socket: &mut Socket, action: SyncAction, data: Value) {
    let payload = SyncPayload {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        transaction_id: format!("fake-{:?}", action),
        source: "STUDIO".to_string(),
        action,
        data,
    };
    socket
        .send(Message::Text(
            serde_json::to_string(&payload).expect("serializable payload"),
        ))
        .await
        .expect("payload sent");
}

async fn next_payload(socket: &mut Socket) -> Option<SyncPayload> {
    loop {
        let message = tokio::time::timeout(WAIT, socket.next()).await.ok()??;
        let message = message.ok()?;
        if let Message::Text(text) = message {
            if let Ok(payload) = serde_json::from_str::<SyncPayload>(&text) {
                return Some(payload);
            }
        }
    }
}

fn project(dir: &Path, name: &str, target: &str) {
    std::fs::create_dir_all(dir.join("src")).expect("src dir");
    std::fs::write(
        dir.join("rovue.yaml"),
        format!("name: {name}\nroot: src\n\ntree:\n  - name: {name}\n    target: {target}\n"),
    )
    .expect("rovue.yaml");
    std::fs::write(dir.join("src").join("meta.yaml"), "ClassName: Folder\n").expect("meta.yaml");
}

fn path_of(payload: &SyncPayload) -> &str {
    payload
        .data
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn normalized(path: &str) -> &str {
    path.strip_prefix("game/")
        .or_else(|| path.strip_prefix("DataModel/"))
        .unwrap_or(path)
}

#[tokio::test]
async fn push_from_a_workspace_root_mirrors_every_project() {
    let workspace = tempfile::tempdir().expect("temp dir");
    let root = workspace.path();
    project(&root.join("a"), "Alpha", "game.Workspace.Alpha");
    project(&root.join("b"), "Beta", "game.ReplicatedStorage.Beta");

    let port = free_port();
    let studio = tokio::spawn(async move {
        let mut socket = connect(port).await;
        send_studio(
            &mut socket,
            SyncAction::ClientHello,
            json!({ "placeId": 0, "jobId": "fake", "pluginVersion": "9.9.9" }),
        )
        .await;

        // Wait for the handshake and for the push to ask for the current tree.
        loop {
            let payload = next_payload(&mut socket).await.expect("a frame");
            if payload.action == SyncAction::RequestSnapshot {
                break;
            }
        }

        // Both rule roots and one ghost under each: the ghosts are only in
        // Studio, so a correct push removes exactly those two.
        send_studio(
            &mut socket,
            SyncAction::StudioSnapshot,
            json!({
                "instances": [
                    {
                        "path": "Workspace/Alpha",
                        "ClassName": "Folder",
                        "Properties": {},
                        "Attributes": {},
                        "Tags": [],
                        "ScriptContent": null
                    },
                    {
                        "path": "Workspace/Alpha/Ghost",
                        "ClassName": "Folder",
                        "Properties": {},
                        "Attributes": {},
                        "Tags": [],
                        "ScriptContent": null
                    },
                    {
                        "path": "ReplicatedStorage/Beta",
                        "ClassName": "Folder",
                        "Properties": {},
                        "Attributes": {},
                        "Tags": [],
                        "ScriptContent": null
                    },
                    {
                        "path": "ReplicatedStorage/Beta/Ghost",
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

        // Collect what the server mirrors. The transfer is done before the
        // push is acknowledged, but the CLI kills the ephemeral server as soon
        // as it gets that acknowledgment, so stop as soon as the four events
        // this test cares about have arrived instead of waiting for the socket
        // to close (a killed process can drop frames it had already queued).
        let mut frames = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let Ok(Some(payload)) =
                tokio::time::timeout(remaining, next_payload(&mut socket)).await
            else {
                break;
            };
            frames.push(payload);
            let seen = |action: SyncAction, path: &str| {
                frames
                    .iter()
                    .any(|frame| frame.action == action && normalized(path_of(frame)) == path)
            };
            if seen(SyncAction::CreateInstance, "Workspace/Alpha")
                && seen(SyncAction::CreateInstance, "ReplicatedStorage/Beta")
                && seen(SyncAction::RemoveInstance, "Workspace/Alpha/Ghost")
                && seen(SyncAction::RemoveInstance, "ReplicatedStorage/Beta/Ghost")
            {
                break;
            }
        }
        frames
    });

    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_rovue"))
        .current_dir(root)
        .args(["push", "--port", &port.to_string(), "--no-strip-defaults"])
        .output()
        .await
        .expect("run rovue push");

    let frames = tokio::time::timeout(Duration::from_secs(20), studio)
        .await
        .expect("the fake Studio finished")
        .expect("the fake Studio task did not panic");

    assert!(
        output.status.success(),
        "push failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut removals: Vec<&str> = Vec::new();
    let mut creates: Vec<&str> = Vec::new();
    for frame in &frames {
        match frame.action {
            SyncAction::RemoveInstance => removals.push(normalized(path_of(frame))),
            SyncAction::CreateInstance => creates.push(normalized(path_of(frame))),
            _ => {}
        }
    }

    assert!(
        creates.contains(&"Workspace/Alpha"),
        "the first project must be mirrored, got creates: {creates:?}"
    );
    assert!(
        creates.contains(&"ReplicatedStorage/Beta"),
        "the second project must be mirrored, got creates: {creates:?}"
    );
    assert!(
        !removals.contains(&"Workspace/Alpha"),
        "a rule root is a container, not a stray instance: {removals:?}"
    );
    assert!(
        !removals.contains(&"ReplicatedStorage/Beta"),
        "a rule root is a container, not a stray instance: {removals:?}"
    );
    assert!(
        removals.contains(&"Workspace/Alpha/Ghost"),
        "an instance only in Studio must be removed: {removals:?}"
    );
    assert!(
        removals.contains(&"ReplicatedStorage/Beta/Ghost"),
        "an instance only in Studio must be removed: {removals:?}"
    );
}
