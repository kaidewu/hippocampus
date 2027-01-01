use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const WIRE_V: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireChange {
    pub change_id: Uuid,
    pub device_id: String,
    pub hlc: String,
    pub entity: String,
    pub entity_id: Uuid,
    pub op: String,
    pub payload: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushRequest {
    pub v: u8,
    pub changes: Vec<WireChange>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PushResponse {
    pub v: u8,
    pub applied: u32,
    pub duplicates: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PullResponse {
    pub v: u8,
    pub changes: Vec<WireChange>,
    pub next_cursor: i64,
    pub has_more: bool,
    #[serde(default)]
    pub head: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PullParams {
    pub after: i64,
}

impl PullParams {
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        let digits = raw?.strip_prefix("after=")?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok().map(|after| Self { after })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncErrorKind {
    Transport,
    Unreachable,
    Unauthorized,
    Rejected,
    TooLarge,
    Unsupported,
    Protocol,
    Apply,
    Storage,
    Certificate,
}

impl SyncErrorKind {
    /// Short lines: the TUI does not wrap them.
    pub fn advice(self) -> &'static [&'static str] {
        match self {
            SyncErrorKind::Certificate => &[
                "Away from home this is expected: nothing was sent",
                "and sync recovers by itself.",
                "At home, compare the fingerprint in the cloud's log",
                "and run: hippocampus cloud relink <url>",
            ],
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CycleReport {
    pub pushed: u32,
    pub pulled: u32,
    pub applied: u32,
    pub duplicates: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobReport {
    pub uploaded: u32,
    pub downloaded: u32,
    pub missing: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Pushed { done: u32 },
    Changes { cursor: i64, head: i64 },
    Blobs { done: u32, total: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootstrapReport {
    pub cycle: CycleReport,
    pub blobs: BlobReport,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncErrorInfo {
    pub kind: SyncErrorKind,
    pub status: Option<u16>,
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatus {
    pub linked: bool,
    pub url: Option<String>,
    pub pending: u64,
    pub cursor: i64,
    pub last_success_ms: Option<i64>,
    pub last_error: Option<SyncErrorInfo>,
    pub next_attempt_ms: Option<i64>,
    pub halted: bool,
    #[serde(default)]
    pub blobs_missing: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncNowResponse {
    pub report: Option<CycleReport>,
    pub error: Option<SyncErrorInfo>,
    pub status: SyncStatus,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_params_parse() {
        let ok = |s| PullParams::parse(Some(s)).map(|p| p.after);
        assert_eq!(ok("after=0"), Some(0));
        assert_eq!(ok("after=42"), Some(42));
        assert_eq!(ok("after=9223372036854775807"), Some(i64::MAX));
        for bad in [
            "after=9223372036854775808",
            "after=-1",
            "after=+1",
            "after=",
            "after=1&x=2",
            "after=1.5",
            "x=1",
            "",
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
        assert_eq!(PullParams::parse(None), None);
    }

    #[test]
    fn pull_response_head_defaults_to_zero() {
        let old = r#"{"v":1,"changes":[],"next_cursor":7,"has_more":false}"#;
        let parsed: PullResponse = serde_json::from_str(old).unwrap();
        assert_eq!(parsed.head, 0);
        assert_eq!(parsed.next_cursor, 7);
    }
}
