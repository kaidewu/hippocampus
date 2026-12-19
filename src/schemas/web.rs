use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub password: String,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionInfo {
    pub expires_in_secs: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_request_debug_redacts() {
        let r = LoginRequest {
            password: "hunter2-invented".into(),
        };
        let shown = format!("{r:?}");
        assert!(!shown.contains("hunter2"));
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn login_request_rejects_unknown_fields() {
        assert!(serde_json::from_str::<LoginRequest>(r#"{"password":"x","extra":1}"#).is_err());
        assert!(serde_json::from_str::<LoginRequest>(r#"{"password":"x"}"#).is_ok());
    }
}
