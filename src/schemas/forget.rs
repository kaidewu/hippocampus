use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::DocKind;

pub const FORGET_V: u8 = 1;

#[derive(Clone, Debug, Deserialize)]
pub struct ForgetRequest {
    pub v: u8,
    pub handle: String,
    #[serde(default)]
    pub with_documents: bool,
    #[serde(default)]
    pub confirm: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ForgetResponse {
    Preview(ForgetPreview),
    Done(ForgetDone),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandleKindName {
    Node,
    Document,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PurgeName {
    Done,
    Busy,
    Clean,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetPreview {
    pub v: u8,
    pub handle: String,
    pub kind: HandleKindName,
    pub label: String,
    pub target_id: Uuid,
    pub merged: u32,
    pub aliases: u32,
    pub links: u32,
    pub attachments: u32,
    pub documents: Vec<ForgetDoc>,
    pub backups: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetDoc {
    pub handle: String,
    pub date: String,
    pub kind: DocKind,
    pub first_line: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetDone {
    pub v: u8,
    pub redacted: u32,
    pub purge: PurgeName,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgetConversationRequest {
    pub v: u8,
    pub session: String,
    #[serde(default)]
    pub confirm: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ForgetConversationResponse {
    Preview(ConversationPreview),
    Done(ForgetDone),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationPreview {
    pub v: u8,
    pub target_id: Uuid,
    pub client: String,
    pub external_id: String,
    pub title: String,
    pub started_at: Option<i64>,
    pub msg_count: Option<i64>,
    pub raw_blobs: u32,
    pub backups: u32,
}

#[cfg(test)]
mod conversation_tests {
    use super::*;

    #[test]
    fn conversation_request_denies_unknown_fields() {
        let ok: ForgetConversationRequest =
            serde_json::from_str(r#"{"v":1,"session":"abc"}"#).unwrap();
        assert_eq!(ok.confirm, None);
        assert!(
            serde_json::from_str::<ForgetConversationRequest>(r#"{"v":1,"session":"a","x":1}"#)
                .is_err()
        );
    }

    #[test]
    fn conversation_response_round_trips_tagged() {
        let r = ForgetConversationResponse::Preview(ConversationPreview {
            v: 1,
            target_id: Uuid::nil(),
            client: "claude-code".into(),
            external_id: "s".into(),
            title: "t".into(),
            started_at: Some(1),
            msg_count: None,
            raw_blobs: 1,
            backups: 0,
        });
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains(r#""status":"preview""#));
        assert_eq!(
            serde_json::from_str::<ForgetConversationResponse>(&json).unwrap(),
            r
        );
    }
}
