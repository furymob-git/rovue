use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CURRENT_PROTOCOL_VERSION: u16 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SyncAction {
    SyncHandshake,
    CreateInstance,
    UpdateProperty,
    UpdateScript,
    RemoveInstance,
    RenameInstance,
    LogMessage,
    TestResult,
    TestTrace,
    RunTests,
    PushTrigger,
    Ack,
    ClientHello,
    ForceOverwriteDisk,
    ForceOverwriteStudio,
    RequestSnapshot,
    StudioSnapshot,
    SyncDiffReport,
    ReconcileChoice,
    /// The server asks a connected Studio to report what a brand-new instance of
    /// each class holds.
    ///
    /// Roblox publishes no default for a property, so Studio is the only
    /// authority; the answer is what lets every later run — with Studio closed —
    /// shorten a sync instead of carrying every untouched value.
    DefaultsRequest,
    /// Studio's answer to [`SyncAction::DefaultsRequest`], chunked like
    /// `STUDIO_SNAPSHOT` so a large capture never becomes one oversized frame.
    DefaultsCapture,
    /// The server already has a newer (or equally new, first-connected) Rovue
    /// plugin session. The receiving plugin must stop syncing: two plugins
    /// writing to the same place in Studio would apply every change twice.
    StudioSuperseded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPayload {
    pub protocol_version: u16,
    pub transaction_id: String,
    pub source: String,
    pub action: SyncAction,
    pub data: Value,
}

/// Only the current protocol version is accepted. Peers that advertise anything
/// else are rejected instead of being allowed to silently corrupt synchronized
/// state.
pub fn is_compatible_protocol_version(version: u16) -> bool {
    version == CURRENT_PROTOCOL_VERSION
}

impl SyncPayload {
    pub fn new(action: SyncAction, data: Value) -> Self {
        Self {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            transaction_id: uuid::Uuid::new_v4().to_string(),
            source: "ROVUE_SERVER".to_string(),
            action,
            data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_payload_advertises_current_protocol_version() {
        let payload = SyncPayload::new(SyncAction::Ack, Value::Null);
        assert_eq!(payload.protocol_version, CURRENT_PROTOCOL_VERSION);
    }

    #[test]
    fn test_runner_actions_use_the_wire_protocol_names() {
        let payload = SyncPayload::new(SyncAction::RunTests, Value::Null);
        let json = serde_json::to_value(payload).unwrap();
        assert_eq!(json["action"], "RUN_TESTS");

        let payload = SyncPayload::new(SyncAction::TestResult, Value::Null);
        let json = serde_json::to_value(payload).unwrap();
        assert_eq!(json["action"], "TEST_RESULT");
    }

    #[test]
    fn protocol_compatibility_accepts_the_current_version_only() {
        assert!(is_compatible_protocol_version(CURRENT_PROTOCOL_VERSION));
        assert!(!is_compatible_protocol_version(
            CURRENT_PROTOCOL_VERSION + 1
        ));
        assert!(!is_compatible_protocol_version(0));
    }

    #[test]
    fn payload_without_a_protocol_version_is_rejected() {
        let payload = serde_json::from_str::<SyncPayload>(
            r#"{
                "transactionId":"missing-version",
                "source":"STUDIO",
                "action":"CLIENT_HELLO",
                "data":{}
            }"#,
        );
        assert!(payload.is_err());
    }

    /// The plugin is shipped from this repository, so a protocol bump that only
    /// updates one side would make every sync fail at handshake. Checked here
    /// (rather than only by `rovue doctor` on a user's machine) so CI catches
    /// the drift before a release tag.
    #[test]
    fn plugin_protocol_version_matches_the_cli() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("plugin")
            .join("src")
            .join("Network")
            .join("init.luau");
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("cannot read {}: {err}", path.display()));
        let plugin_version = source
            .lines()
            .find_map(|line| {
                let rest = line.trim().strip_prefix("Network.PROTOCOL_VERSION")?;
                let rest = rest.trim_start().strip_prefix('=')?.trim();
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u16>().ok()
            })
            .unwrap_or_else(|| {
                panic!(
                    "no `Network.PROTOCOL_VERSION = <number>` line in {}",
                    path.display()
                )
            });
        assert_eq!(
            plugin_version,
            CURRENT_PROTOCOL_VERSION,
            "{} advertises protocol {}, but the CLI is on {}. Update both sides together.",
            path.display(),
            plugin_version,
            CURRENT_PROTOCOL_VERSION
        );
    }
}
