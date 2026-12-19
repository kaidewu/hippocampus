use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const CAPTURE_V: u8 = 1;

#[derive(Clone, Debug, Deserialize)]
pub struct HookInput {
    pub session_id: String,
    pub transcript_path: PathBuf,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureSpool {
    pub v: u8,
    pub session_id: String,
    pub transcript_path: PathBuf,
    pub project: Option<String>,
    pub queued_at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureAccepted {
    pub v: u8,
    pub queued: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_input_ignores_unknown_keys() {
        let h: HookInput = serde_json::from_str(
            r#"{"session_id":"s","transcript_path":"/x/s.jsonl","prompt_id":"p","new":{"a":1}}"#,
        )
        .unwrap();
        assert_eq!(h.session_id, "s");
        assert_eq!(h.cwd, None);
    }

    #[test]
    fn spool_denies_unknown_fields_and_round_trips() {
        let s = CaptureSpool {
            v: CAPTURE_V,
            session_id: "s".into(),
            transcript_path: "/x/s.jsonl".into(),
            project: None,
            queued_at_ms: 5,
        };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<CaptureSpool>(&json).unwrap(), s);
        let extra = json.replace("\"v\":1", "\"v\":1,\"x\":1");
        assert!(serde_json::from_str::<CaptureSpool>(&extra).is_err());
    }
}
