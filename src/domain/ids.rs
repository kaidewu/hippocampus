use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;
use uuid::{Uuid, uuid};

use super::types::{EdgeType, PersonaSection};

pub const DOC_NS: Uuid = uuid!("835d8d3b-d06b-5d62-a4b3-da35a0bc0c36");
pub const PERSONA_NS: Uuid = uuid!("95f72365-0550-5d8f-8f32-a7f81ba4277b");
pub const EDGE_NS: Uuid = uuid!("5db7872c-89de-5eb7-a2bd-3e2d0fabf890");
pub const MARKER_NS: Uuid = uuid!("107ddf6d-e768-5d28-ab9d-ca00ffdb00a4");
pub const BLOB_NS: Uuid = uuid!("4e9b2b9e-63ec-5a14-b891-00aecb4f7867");
pub const CONVERSATION_NS: Uuid = uuid!("947cd63f-46d2-5c8a-8c66-200522470325");
pub const AGENT_K_MARKER: &str = "migration:agent-k";

pub fn normalize_text(s: &str) -> String {
    s.nfc()
        .collect::<String>()
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_owned()
}

pub fn text_hash(norm: &str) -> String {
    Sha256::digest(norm.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn document_id(hash_hex: &str) -> Uuid {
    Uuid::new_v5(&DOC_NS, hash_hex.as_bytes())
}

pub fn edge_id(src: &Uuid, dst: &Uuid, t: &EdgeType) -> Uuid {
    let mut name = Vec::with_capacity(32 + t.as_str().len());
    name.extend_from_slice(src.as_bytes());
    name.extend_from_slice(dst.as_bytes());
    name.extend_from_slice(t.as_str().as_bytes());
    Uuid::new_v5(&EDGE_NS, &name)
}

pub fn persona_id(s: PersonaSection) -> Uuid {
    Uuid::new_v5(&PERSONA_NS, s.as_str().as_bytes())
}

pub fn marker_id(name: &str) -> Uuid {
    Uuid::new_v5(&MARKER_NS, name.as_bytes())
}

pub fn blob_id(sha256: &str) -> Uuid {
    Uuid::new_v5(&BLOB_NS, sha256.as_bytes())
}

pub fn conversation_id(client: &str, external_id: &str) -> Uuid {
    let name = format!("{client}\0{external_id}");
    Uuid::new_v5(&CONVERSATION_NS, name.as_bytes())
}

pub fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Version;

    #[test]
    fn namespaces_match_derivation() {
        assert_eq!(
            DOC_NS,
            Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hippocampus/document/v1")
        );
        assert_eq!(
            EDGE_NS,
            Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hippocampus/edge/v1")
        );
    }

    #[test]
    fn persona_ids_are_v5_deterministic_and_distinct() {
        assert_eq!(
            PERSONA_NS,
            Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hippocampus/persona/v1")
        );
        let ids: std::collections::HashSet<_> =
            PersonaSection::ALL.iter().map(|s| persona_id(*s)).collect();
        assert_eq!(ids.len(), 6);
        let id = persona_id(PersonaSection::Identity);
        assert_eq!(id, persona_id(PersonaSection::Identity));
        assert_eq!(id.get_version(), Some(Version::Sha1));
    }

    #[test]
    fn marker_ids_are_v5_deterministic() {
        assert_eq!(
            MARKER_NS,
            Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hippocampus/marker/v1")
        );
        let id = marker_id(AGENT_K_MARKER);
        assert_eq!(id.to_string(), "99e80993-054f-5e75-8c84-aa9a4d0508ff");
        assert_eq!(id.get_version(), Some(Version::Sha1));
        assert_eq!(id, marker_id(AGENT_K_MARKER));
        assert_ne!(id, marker_id("migration:other"));
    }

    #[test]
    fn document_id_is_v5_and_deterministic() {
        let h = text_hash("hello");
        let id = document_id(&h);
        assert_eq!(id.get_version(), Some(Version::Sha1));
        assert_eq!(id, document_id(&h));
        assert_ne!(id, document_id(&text_hash("hello!")));
    }

    #[test]
    fn text_hash_is_lowercase_hex_sha256() {
        assert_eq!(
            text_hash(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn edges_are_directed() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let t = EdgeType::new("friend_of").unwrap();
        assert_ne!(edge_id(&a, &b, &t), edge_id(&b, &a, &t));
        assert_eq!(edge_id(&a, &b, &t), edge_id(&a, &b, &t));
        assert_ne!(
            edge_id(&a, &b, &t),
            edge_id(&a, &b, &EdgeType::new("knows").unwrap())
        );
        assert_eq!(edge_id(&a, &b, &t).get_version(), Some(Version::Sha1));
    }

    #[test]
    fn normalize_text_rules() {
        assert_eq!(normalize_text("a\r\nb \n"), "a\nb");
        assert_eq!(normalize_text("a\rb"), "a\nb");
    }

    #[test]
    fn nfd_and_nfc_hash_equal() {
        let (d, c) = (normalize_text("e\u{301}"), normalize_text("\u{e9}"));
        assert_eq!(d, c);
        assert_eq!(text_hash(&d), text_hash(&c));
    }

    #[test]
    fn archive_ids_are_v5_and_match_derivation() {
        assert_eq!(
            BLOB_NS,
            Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hippocampus/blob/v1")
        );
        assert_eq!(
            CONVERSATION_NS,
            Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hippocampus/conversation/v1")
        );
        let blob = blob_id(&text_hash(""));
        assert_eq!(blob.to_string(), "dea89605-f6a5-5535-85c3-e76a577dd3c1");
        assert_eq!(blob.get_version(), Some(Version::Sha1));
        let conv = conversation_id("claude-code", "s-1");
        assert_eq!(conv.to_string(), "311fdad6-8070-54e7-93af-cedff28e5273");
        assert_eq!(conv.get_version(), Some(Version::Sha1));
        assert_eq!(conv, conversation_id("claude-code", "s-1"));
        assert_ne!(conversation_id("a", "b/c"), conversation_id("a/b", "c"));
    }

    #[test]
    fn sha256_hex_check() {
        assert!(is_sha256_hex(&text_hash("x")));
        assert!(!is_sha256_hex(&"a".repeat(63)));
        assert!(!is_sha256_hex(&"A".repeat(64)));
        assert!(!is_sha256_hex(&format!("g{}", "a".repeat(63))));
        assert!(!is_sha256_hex("../"));
    }
}
