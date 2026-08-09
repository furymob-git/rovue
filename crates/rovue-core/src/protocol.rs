use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    PushTrigger,
    Ack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPayload {
    pub transaction_id: String,
    pub source: String,
    pub action: SyncAction,
    pub data: Value,
}

impl SyncPayload {
    pub fn new(action: SyncAction, data: Value) -> Self {
        Self {
            transaction_id: uuid::Uuid::new_v4().to_string(),
            source: "ROVUE_SERVER".to_string(),
            action,
            data,
        }
    }
}
