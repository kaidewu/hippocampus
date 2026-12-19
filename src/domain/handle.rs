use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::validate::{ErrorCode, Issue};

pub const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
pub const KEY_LEN: usize = 16;
pub const MIN_LEN: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleKind {
    Node,
    Document,
}

impl HandleKind {
    pub fn prefix(&self) -> char {
        match self {
            HandleKind::Node => 'n',
            HandleKind::Document => 'd',
        }
    }
}

pub fn handle_key(id: &Uuid) -> String {
    let digest = Sha256::digest(id.as_bytes());
    let bits = digest[..10]
        .iter()
        .fold(0u128, |acc, b| acc << 8 | u128::from(*b));
    (0..KEY_LEN)
        .map(|i| ALPHABET[(bits >> (75 - 5 * i) & 31) as usize] as char)
        .collect()
}

pub fn parse_handle(s: &str) -> Result<(HandleKind, String), Issue> {
    let bad = || {
        Issue::new(
            ErrorCode::InvalidHandle,
            format!("handle {s:?} must look like n:<6-16 chars> or d:<6-16 chars>"),
        )
    };
    let lower = s.trim().to_lowercase();
    let (kind, key) = match lower.split_once(':') {
        Some(("n", key)) => (HandleKind::Node, key),
        Some(("d", key)) => (HandleKind::Document, key),
        _ => return Err(bad()),
    };
    let valid =
        (MIN_LEN..=KEY_LEN).contains(&key.len()) && key.bytes().all(|b| ALPHABET.contains(&b));
    if !valid {
        return Err(bad());
    }
    Ok((kind, key.to_owned()))
}

fn lcp(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}

pub fn shortest_unique_len(key: &str, prev: Option<&str>, next: Option<&str>) -> usize {
    [prev, next]
        .into_iter()
        .flatten()
        .map(|n| lcp(key, n) + 1)
        .fold(MIN_LEN, usize::max)
        .min(KEY_LEN)
}

pub fn render(kind: HandleKind, key: &str, len: usize) -> String {
    format!("{}:{}", kind.prefix(), &key[..len.min(key.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_sixteen_alphabet_chars_and_deterministic() {
        let id = Uuid::now_v7();
        let key = handle_key(&id);
        assert_eq!(key.len(), 16);
        assert!(key.bytes().all(|b| ALPHABET.contains(&b)));
        assert_eq!(key, handle_key(&id));
    }

    #[test]
    fn v7_burst_has_distinct_short_prefixes() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..1000 {
            seen.insert(handle_key(&Uuid::now_v7())[..6].to_owned());
        }
        assert!(seen.len() >= 990, "only {} distinct", seen.len());
    }

    #[test]
    fn parse_accepts_and_normalizes() {
        assert_eq!(
            parse_handle("N:7KQ2M9").unwrap(),
            (HandleKind::Node, "7kq2m9".into())
        );
        assert_eq!(
            parse_handle(" d:7kq2m9abcdefghjk ").unwrap().0,
            HandleKind::Document
        );
    }

    #[test]
    fn parse_rejects_bad_handles() {
        for s in [
            "n:7kq2m",
            "x:7kq2m9",
            "n:7kq2mi",
            "n:7kq2ml",
            "n:7kq2mo",
            "n:7kq2mu",
            "7kq2m9",
            "n:7kq2m9abcdefghjkm",
            "n:",
        ] {
            assert_eq!(
                parse_handle(s).unwrap_err().code,
                ErrorCode::InvalidHandle,
                "{s}"
            );
        }
    }

    #[test]
    fn shortest_unique_len_follows_neighbours() {
        let key = "abcdef0123456789";
        assert_eq!(shortest_unique_len(key, Some("zzzzzzzzzzzzzzzz"), None), 6);
        assert_eq!(shortest_unique_len(key, Some("abcdef9999999999"), None), 7);
        assert_eq!(shortest_unique_len(key, None, Some("abcdef012999999")), 10);
        assert_eq!(shortest_unique_len(key, Some(key), None), 16);
        assert_eq!(shortest_unique_len(key, None, None), 6);
    }

    #[test]
    fn render_prefixes_kind() {
        assert_eq!(render(HandleKind::Node, "abcdef0123456789", 7), "n:abcdef0");
        assert_eq!(
            render(HandleKind::Document, "abcdef0123456789", 6),
            "d:abcdef"
        );
    }
}
