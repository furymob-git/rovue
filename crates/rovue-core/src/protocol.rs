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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPayload {
    #[serde(default)]
    pub protocol_version: Option<u16>,
    pub transaction_id: String,
    pub source: String,
    pub action: SyncAction,
    pub data: Value,
}

impl SyncPayload {
    pub fn new(action: SyncAction, data: Value) -> Self {
        Self {
            protocol_version: Some(CURRENT_PROTOCOL_VERSION),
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
        assert_eq!(payload.protocol_version, Some(CURRENT_PROTOCOL_VERSION));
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
    fn legacy_payload_without_version_remains_readable() {
        let payload: SyncPayload = serde_json::from_str(
            r#"{
                "transactionId":"legacy",
                "source":"STUDIO",
                "action":"CLIENT_HELLO",
                "data":{}
            }"#,
        )
        .unwrap();
        assert_eq!(payload.protocol_version, None);
        assert_eq!(payload.action, SyncAction::ClientHello);
    }
}
