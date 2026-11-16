use anyhow::{anyhow, Context, Result};
use futures_util::{SinkExt, StreamExt};
use rovue_core::protocol::{SyncAction, SyncPayload};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

type SyncSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const PORT_PROBE_TIMEOUT: Duration = Duration::from_millis(300);
const SERVER_START_TIMEOUT: Duration = Duration::from_secs(10);
const STUDIO_WAIT_TIMEOUT: Duration = Duration::from_secs(15);

/// A live WebSocket session with the Rovue server.
///
/// If no server is already listening on the configured port, one is started
/// just for this command and stopped again when the session is dropped. This
/// lets `push`, `pull`, and `sync` work without a long-running `rovue serve`.
pub struct ServerSession {
    socket: SyncSocket,
    child: Option<Child>,
}

impl ServerSession {
    /// Connect to the server on `port`, starting an ephemeral one if needed.
    ///
    /// When `require_studio` is set, the call blocks until a Roblox Studio
    /// plugin is connected so a manual sync never operates on an empty place.
    pub async fn connect(port: u16, require_studio: bool) -> Result<Self> {
        let child = if port_is_open(port) {
            None
        } else {
            Some(spawn_server(port)?)
        };

        if !wait_for_port(port, SERVER_START_TIMEOUT).await {
            return Err(anyhow!(
                "Rovue server did not start on port {port}. Run `rovue serve` manually to see why."
            ));
        }

        let url = format!("ws://127.0.0.1:{port}");
        let (socket, _) = connect_async(&url)
            .await
            .with_context(|| format!("could not connect to Rovue server at {url}"))?;

        let mut session = Self { socket, child };
        if require_studio {
            session.wait_for_studio().await?;
        }
        Ok(session)
    }

    pub async fn send(&mut self, payload: &SyncPayload) -> Result<()> {
        let text = serde_json::to_string(payload)?;
        self.socket.send(Message::Text(text)).await?;
        Ok(())
    }

    pub async fn wait_for_ack(&mut self, wait: Duration) -> Result<SyncPayload> {
        let result = timeout(wait, async {
            while let Some(message) = self.socket.next().await {
                match message {
                    Ok(Message::Text(text)) => {
                        if let Ok(incoming) = serde_json::from_str::<SyncPayload>(&text) {
                            if incoming.action == SyncAction::Ack {
                                return Ok(incoming);
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(error) => return Err(anyhow!("WebSocket error: {error}")),
                }
            }
            Err(anyhow!(
                "connection closed before receiving server acknowledgment"
            ))
        })
        .await;

        match result {
            Ok(inner) => inner,
            Err(_) => Err(anyhow!(
                "timed out waiting for acknowledgment from Rovue server"
            )),
        }
    }

    async fn wait_for_studio(&mut self) -> Result<()> {
        let result = timeout(STUDIO_WAIT_TIMEOUT, async {
            while let Some(message) = self.socket.next().await {
                match message {
                    Ok(Message::Text(text)) => {
                        if let Ok(incoming) = serde_json::from_str::<SyncPayload>(&text) {
                            if incoming.action == SyncAction::ClientHello
                                && incoming.source == "STUDIO"
                            {
                                return Ok(());
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(error) => return Err(anyhow!("WebSocket error: {error}")),
                }
            }
            Err(anyhow!(
                "connection closed before the Studio plugin connected"
            ))
        })
        .await;

        match result {
            Ok(inner) => inner,
            Err(_) => Err(anyhow!(
                "timed out waiting for the Roblox Studio plugin. Open Studio, enable the Rovue plugin, then retry."
            )),
        }
    }
}

impl Drop for ServerSession {
    fn drop(&mut self) {
        // Only stop a server this session started; an external `rovue serve`
        // must keep running.
        if let Some(child) = self.child.as_mut() {
            // Best-effort signal; `kill_on_drop(true)` on the spawn guarantees
            // the child is reaped/killed when the handle is dropped below.
            let _ = child.start_kill();
        }
    }
}

fn spawn_server(port: u16) -> Result<Child> {
    let executable = std::env::current_exe().context("could not resolve the Rovue executable")?;
    let mut command = Command::new(executable);
    command
        .arg("serve")
        .arg("--address")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        // The command runs where the project is, so `serve` must resolve that
        // directory exactly like a manual `rovue serve` would: a `rovue.yaml`
        // here is one project, and a directory that only holds projects is a
        // merged workspace. Passing `--watch-dir` instead forced a single
        // default project (`src`, no tree rules), so `rovue push` from a
        // workspace root mirrored an empty tree onto Studio and removed every
        // scoped instance it claimed was no longer on disk.
        .arg("--project")
        .arg(".")
        // A forced sync must never open Studio's reconciliation modal, and the
        // command that started this server decides the transfer itself: acting
        // on connect would race it.
        .arg("--no-reconcile")
        .env("ROVUE_EPHEMERAL_SERVER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
        .spawn()
        .context("could not start the Rovue server for this sync")
}

fn port_is_open(port: u16) -> bool {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    TcpStream::connect_timeout(&addr, PORT_PROBE_TIMEOUT).is_ok()
}

async fn wait_for_port(port: u16, wait: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + wait;
    while tokio::time::Instant::now() < deadline {
        if port_is_open(port) {
            return true;
        }
        sleep(Duration::from_millis(150)).await;
    }
    false
}
