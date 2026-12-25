use std::fs;
use std::path::Path;

const FORBIDDEN: [&str; 13] = [
    "storage::",
    "sqlx",
    "rusqlite",
    "SqliteStorage",
    "PgStorage",
    "services::",
    "db_path",
    "std::fs",
    "fs::File",
    "OpenOptions",
    "tracing::",
    "api::",
    "ConfigFile",
];

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push((
                path.display().to_string(),
                fs::read_to_string(&path).unwrap(),
            ));
        }
    }
}

fn tui_sources() -> Vec<(String, String)> {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cli/tui"),
        &mut files,
    );
    files
}

#[test]
fn tui_never_touches_storage_files_or_logs() {
    let files = tui_sources();
    assert!(files.len() >= 6, "only {} files scanned", files.len());
    for (path, text) in &files {
        for token in FORBIDDEN {
            assert!(!text.contains(token), "{path} contains {token}");
        }
    }
}

#[test]
fn client_constructor_takes_addr_and_token_only() {
    let files = tui_sources();
    let client = files
        .iter()
        .find(|(p, _)| p.ends_with("client.rs"))
        .unwrap();
    assert!(
        client
            .1
            .contains("pub fn new(addr: SocketAddr, token: Option<String>)")
    );
}
