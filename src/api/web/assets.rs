use rust_embed::{EmbeddedFile, RustEmbed};

#[derive(RustEmbed)]
#[folder = "web/dist/"]
#[allow_missing = true]
struct WebDist;

#[derive(Clone, Copy)]
pub struct WebAssets {
    get: fn(&str) -> Option<EmbeddedFile>,
}

impl WebAssets {
    pub fn embedded() -> Self {
        Self::new(WebDist::get)
    }

    pub fn new(get: fn(&str) -> Option<EmbeddedFile>) -> Self {
        Self { get }
    }

    pub fn index(&self) -> Option<EmbeddedFile> {
        (self.get)("index.html")
    }

    pub fn file(&self, path: &str) -> Option<EmbeddedFile> {
        (self.get)(path)
    }
}

pub fn path_is_safe(path: &str) -> bool {
    !path.contains(['\\', '\0']) && path.split('/').all(|s| s != ".." && s != ".")
}

pub fn encode_next(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_encoding() {
        assert_eq!(encode_next("/search"), "%2Fsearch");
        assert_eq!(encode_next("/library?t=Person"), "%2Flibrary%3Ft%3DPerson");
        assert_eq!(encode_next("/a-b_c.d~e"), "%2Fa-b_c.d~e");
        assert_eq!(encode_next("/é"), "%2F%C3%A9");
    }

    #[test]
    fn guard_rejects_traversal() {
        assert!(path_is_safe("/assets/app.js"));
        assert!(!path_is_safe("/assets/../x"));
        assert!(!path_is_safe("/./x"));
        assert!(!path_is_safe("/assets/a\\b"));
        assert!(!path_is_safe("/a\0b"));
    }
}
