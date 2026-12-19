use std::fmt;

use sha2::{Digest, Sha256};

const ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
const PASSWORD_LEN: usize = 24;
const GROUP: usize = 6;
const DEVICE_PREFIX: &str = "hpd_";
const DEVICE_BYTES: usize = 32;
const SESSION_PREFIX: &str = "hps_";
const SESSION_BYTES: usize = 32;
pub const MIN_ADMIN_PASSWORD: usize = 16;
pub const MAX_ADMIN_PASSWORD: usize = 256;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasswordError {
    #[error("admin password must be at least {MIN_ADMIN_PASSWORD} characters")]
    TooShort,
    #[error("admin password must be at most {MAX_ADMIN_PASSWORD} characters")]
    TooLong,
    #[error("admin password must not contain control characters")]
    Control,
}

#[derive(Clone, PartialEq, Eq)]
pub struct AdminPassword(String);

impl AdminPassword {
    pub fn parse(raw: &str) -> Result<Self, PasswordError> {
        let core = Self::normalize(raw);
        if core.chars().any(char::is_control) {
            return Err(PasswordError::Control);
        }
        match core.len() {
            n if n < MIN_ADMIN_PASSWORD => Err(PasswordError::TooShort),
            n if n > MAX_ADMIN_PASSWORD => Err(PasswordError::TooLong),
            _ => Ok(Self(core)),
        }
    }

    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = [0u8; PASSWORD_LEN];
        getrandom::fill(&mut bytes)?;
        let core = bytes
            .iter()
            .map(|b| char::from(ALPHABET[usize::from(b & 31)]))
            .collect();
        Ok(Self(core))
    }

    pub fn normalize(raw: &str) -> String {
        raw.chars()
            .filter(|c| *c != '-' && !c.is_whitespace())
            .collect()
    }

    pub fn core(&self) -> &str {
        &self.0
    }

    pub fn grouped(&self) -> String {
        self.0
            .as_bytes()
            .chunks(GROUP)
            .filter_map(|c| std::str::from_utf8(c).ok())
            .collect::<Vec<_>>()
            .join("-")
    }
}

impl fmt::Debug for AdminPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct DeviceToken(String);

impl DeviceToken {
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = [0u8; DEVICE_BYTES];
        getrandom::fill(&mut bytes)?;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self(format!("{DEVICE_PREFIX}{hex}")))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn digest(&self) -> [u8; 32] {
        Self::digest_of(&self.0)
    }

    pub fn digest_of(token: &str) -> [u8; 32] {
        Sha256::digest(token.as_bytes()).into()
    }
}

impl fmt::Debug for DeviceToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

fn well_formed(token: &str, prefix: &str, bytes: usize) -> bool {
    token.strip_prefix(prefix).is_some_and(|rest| {
        rest.len() == bytes * 2 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub fn well_formed_device(token: &str) -> bool {
    well_formed(token, DEVICE_PREFIX, DEVICE_BYTES)
}

#[derive(Clone, PartialEq, Eq)]
pub struct SessionToken(String);

impl SessionToken {
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = [0u8; SESSION_BYTES];
        getrandom::fill(&mut bytes)?;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self(format!("{SESSION_PREFIX}{hex}")))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn digest(&self) -> [u8; 32] {
        Self::digest_of(&self.0)
    }

    pub fn digest_of(token: &str) -> [u8; 32] {
        Sha256::digest(token.as_bytes()).into()
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

pub fn well_formed_session(token: &str) -> bool {
    well_formed(token, SESSION_PREFIX, SESSION_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_shape() {
        let a = AdminPassword::generate().unwrap();
        let b = AdminPassword::generate().unwrap();
        assert_eq!(a.core().len(), PASSWORD_LEN);
        assert!(a.core().bytes().all(|c| ALPHABET.contains(&c)));
        let groups: Vec<_> = a.grouped().split('-').map(str::to_owned).collect();
        assert_eq!(groups.len(), 4);
        assert!(groups.iter().all(|g| g.len() == GROUP));
        assert_ne!(a, b);
    }

    #[test]
    fn password_normalizes_dashes_and_space() {
        let p = AdminPassword::generate().unwrap();
        let typed = format!(" {} \n", p.grouped().replace('-', " - "));
        assert_eq!(AdminPassword::normalize(&typed), p.core());
        assert_eq!(AdminPassword::normalize(&p.grouped()), p.core());
    }

    #[test]
    fn parse_enforces_bounds_and_control_chars() {
        let ok = "a".repeat(MIN_ADMIN_PASSWORD);
        assert_eq!(AdminPassword::parse(&ok).unwrap().core(), ok);
        assert_eq!(AdminPassword::parse(&ok[1..]), Err(PasswordError::TooShort));
        let max = "a".repeat(MAX_ADMIN_PASSWORD);
        assert!(AdminPassword::parse(&max).is_ok());
        assert_eq!(
            AdminPassword::parse(&format!("{max}a")),
            Err(PasswordError::TooLong)
        );
        assert_eq!(
            AdminPassword::parse(&format!("{ok}\u{7}")),
            Err(PasswordError::Control)
        );
    }

    #[test]
    fn parse_applies_normalize() {
        let typed = format!(" {}-{} \n", "a".repeat(10), "b".repeat(10));
        let p = AdminPassword::parse(&typed).unwrap();
        assert_eq!(p.core(), format!("{}{}", "a".repeat(10), "b".repeat(10)));
        assert_eq!(
            AdminPassword::parse("aaaaaaaa-bbbb \n"),
            Err(PasswordError::TooShort)
        );
    }

    #[test]
    fn debug_is_redacted() {
        let p = AdminPassword::generate().unwrap();
        let t = DeviceToken::generate().unwrap();
        assert_eq!(format!("{p:?}"), "<redacted>");
        assert_eq!(format!("{t:?}"), "<redacted>");
    }

    #[test]
    fn device_token_shape_and_digest() {
        let t = DeviceToken::generate().unwrap();
        assert!(t.expose().starts_with("hpd_"));
        assert_eq!(t.expose().len(), 4 + 64);
        assert!(well_formed_device(t.expose()));
        let expected: [u8; 32] = Sha256::digest(t.expose().as_bytes()).into();
        assert_eq!(t.digest(), expected);
        assert_eq!(DeviceToken::digest_of(t.expose()), expected);
        let local = format!("hpl_{}", &t.expose()[4..]);
        assert!(!well_formed_device(&local));
        assert!(!well_formed_device(&t.expose().to_uppercase()));
        assert!(!well_formed_device(&t.expose()[..t.expose().len() - 1]));
        assert_ne!(t, DeviceToken::generate().unwrap());
    }

    #[test]
    fn session_token_shape() {
        let t = SessionToken::generate().unwrap();
        assert!(t.expose().starts_with("hps_"));
        assert_eq!(t.expose().len(), 4 + 64);
        assert!(well_formed_session(t.expose()));
        let expected: [u8; 32] = Sha256::digest(t.expose().as_bytes()).into();
        assert_eq!(t.digest(), expected);
        assert_ne!(t, SessionToken::generate().unwrap());
    }

    #[test]
    fn session_debug_redacted() {
        let t = SessionToken::generate().unwrap();
        assert_eq!(format!("{t:?}"), "<redacted>");
    }

    #[test]
    fn well_formed_session_rejects_bad_shapes() {
        let t = SessionToken::generate().unwrap();
        let device = DeviceToken::generate().unwrap();
        assert!(!well_formed_session(device.expose()));
        assert!(!well_formed_session(&t.expose().to_uppercase()));
        assert!(!well_formed_session(&t.expose()[..t.expose().len() - 1]));
        assert!(!well_formed_session(&format!("{}a", t.expose())));
    }
}
