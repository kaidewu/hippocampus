use crate::agentk_fixture;
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agentk_fixture::*;
use clap::Parser;
use common::{call, mcp_client, spawn_service, text_of};
use hippocampus::cli::config::ConfigFile;
use hippocampus::cli::migrate::{self, report_text};
use hippocampus::cli::{Cli, CliError, Command};
use hippocampus::domain::EnglishCheck;
use hippocampus::schemas::WrittenCounts;
use hippocampus::schemas::config::{CloudLink, Config};
use hippocampus::services::migrate::{MigrateError, plan, read_agent_k};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::SqliteStorage;
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

fn source() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let path = rt.block_on(build(dir.path()));
    (dir, path)
}

fn migrate_cli(src: &Path, extra: &[&Path], dry_run: bool) -> Result<(), CliError> {
    let home = TempDir::new().unwrap();
    migrate_with(
        src,
        extra,
        dry_run,
        ConfigFile::at(home.path().join("config.json")),
    )
}

fn migrate_with(
    src: &Path,
    extra: &[&Path],
    dry_run: bool,
    file: ConfigFile,
) -> Result<(), CliError> {
    let mut args: Vec<&std::ffi::OsStr> = vec!["hippocampus".as_ref(), "migrate".as_ref()];
    args.push("agent-k".as_ref());
    args.push(src.as_os_str());
    if dry_run {
        args.push("--dry-run".as_ref());
    }
    for p in extra {
        args.push("--db".as_ref());
        args.push(p.as_os_str());
    }
    let Command::Migrate(cmd) = Cli::try_parse_from(args).unwrap().command else {
        unreachable!()
    };
    migrate::run_with(cmd, || Ok(file))
}

fn sha(path: &Path) -> Vec<u8> {
    Sha256::digest(std::fs::read(path).unwrap()).to_vec()
}

#[test]
fn dry_run_writes_nothing() {
    let (_s, src) = source();
    let before = sha(&src);
    let tmp = TempDir::new().unwrap();
    let never = tmp.path().join("never.db");
    migrate_cli(&src, &[&never], true).unwrap();
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    assert!(!never.exists());
    assert!(!tmp.path().join("blobs").exists());
    assert_eq!(sha(&src), before);
}

#[test]
fn real_run_then_second_run_is_refused() {
    let (_s, src) = source();
    let before = sha(&src);
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("h.db");
    migrate_cli(&src, &[&db], false).unwrap();
    assert!(db.exists());
    let store = tmp.path().join("blobs");
    assert_eq!(std::fs::read_dir(&store).unwrap().count(), 5);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&store), 0o700);
        for f in std::fs::read_dir(&store).unwrap() {
            assert_eq!(mode(&f.unwrap().path()), 0o600);
        }
    }
    let err = migrate_cli(&src, &[&db], false).unwrap_err();
    assert!(
        matches!(err, CliError::Migrate(MigrateError::AlreadyMigrated)),
        "{err:?}"
    );
    assert_eq!(sha(&src), before);
}

#[test]
fn target_held_by_another_process_is_refused() {
    let (_s, src) = source();
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("h2.db");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let held = rt.block_on(SqliteStorage::open(&db)).unwrap();
    let err = migrate_cli(&src, &[&db], false).unwrap_err();
    assert!(
        matches!(err, CliError::Migrate(MigrateError::TargetInUse)),
        "{err:?}"
    );
    drop(held);
}

#[test]
fn target_in_the_agent_k_folder_is_refused() {
    let (dir, src) = source();
    let listing = |p: &Path| {
        let mut v: Vec<_> = std::fs::read_dir(p)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        v.sort();
        v
    };
    let before = listing(dir.path());
    let err = migrate_cli(&src, &[&dir.path().join("h.db")], false).unwrap_err();
    assert!(
        matches!(err, CliError::Migrate(MigrateError::TargetBesideSource)),
        "{err:?}"
    );
    assert_eq!(listing(dir.path()), before);
}

const DRY: &str = "agent-k migration · dry run, nothing written
entity             source  planned  dropped / added
nodes                  10        9  dropped_type 1
node_aliases            8        5  dropped_node 1, empty 1, same_as_name 1, duplicate 1 / original_name 1
edges                   7        6  dropped_node 1
documents               8        7  duplicate_text 1
node_documents         10        8  dropped_node 1, duplicate 1
originals              15        9  dropped_node 2, same_as_current 3, duplicate_text 1
persona                 6        6
conversations           3        3
blobs                   5        5
attachments             6        4  dropped_node 1, duplicate 1
types: Formulation->Theme 1, Injury->Health 1, Garment->Item 1, Outfit->Item 0, Occasion->dropped 1
edge notes folded: occurred_at 2, confidence 2, valid_from 2
document lang: original:es 2, original:en 2, original:und 1, detected:en 2
blob files: 5, 171 bytes, unreferenced 2
changes: 63 (incl. marker)
";

#[test]
fn report_text_snapshots() {
    let mut report = expected_report();
    assert_eq!(report_text(&report), DRY);
    report.dry_run = false;
    report.blob_files = Some(hippocampus::schemas::BlobFiles {
        written: 5,
        existing: 0,
    });
    report.written = Some(WrittenCounts {
        nodes: 9,
        node_aliases: 5,
        edges: 6,
        documents: 7,
        node_documents: 8,
        originals: 9,
        persona: 6,
        conversations: 3,
        blobs: 5,
        attachments: 4,
        changes: 63,
    });
    let written = DRY.replace("dry run, nothing written", "written and verified")
        + "written: nodes 9, node_aliases 5, edges 6, documents 7, node_documents 8, originals 9, persona 6, conversations 3, blobs 5, attachments 4, changes 63\nblob files: written 5, already present 0\n";
    assert_eq!(report_text(&report), written);
}

#[tokio::test]
async fn migrated_rows_are_served_over_mcp() {
    let src_dir = TempDir::new().unwrap();
    let src = build(src_dir.path()).await;
    let dir = TempDir::new().unwrap();
    let storage = Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let dynamic: Arc<dyn Storage> = storage.clone();
    let memory = MemoryService::open(dynamic, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let rows = read_agent_k(&src).await.unwrap();
    memory
        .migrate_agent_k(
            plan(rows, &EnglishCheck::new()).unwrap(),
            &BlobStore::beside(&dir.path().join("h.db")),
        )
        .await
        .unwrap();
    storage.close().await;
    drop(memory);
    drop(storage);

    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "migrated").await;
    let brief = text_of(&call(&client, "brief", json!({})).await);
    assert!(brief.contains("Name: Lior Brandt"), "{brief}");
    assert!(brief.contains("Sobremesa"), "{brief}");

    let found = text_of(&call(&client, "recall", json!({"query": "paseo junto al mar"})).await);
    assert!(found.contains("Fui a dar un paseo lento"), "{found}");
    let handle = found
        .split_whitespace()
        .find(|w| w.starts_with("d:"))
        .expect(&found);
    let page = text_of(&call(&client, "read", json!({"handle": handle})).await);
    assert!(
        page.contains("Fui a dar un paseo lento junto al mar."),
        "{page}"
    );
}

fn cloud_config(home: &Path, url: &str, token: &str, id: uuid::Uuid) -> ConfigFile {
    let file = ConfigFile::at(home.join("config.json"));
    let link = CloudLink {
        url: url.to_owned(),
        token: token.to_owned(),
        token_id: id,
        authority: None,
    };
    file.save(&Config {
        cloud: Some(link),
        ..Config::default()
    })
    .unwrap();
    file
}

fn unreachable_config(home: &Path) -> ConfigFile {
    let token = format!("hpd_{}", "a".repeat(64));
    cloud_config(home, "http://127.0.0.1:1", &token, uuid::Uuid::now_v7())
}

#[test]
fn migrate_fails_closed_when_cloud_unreachable() {
    let (_s, src) = source();
    let home = TempDir::new().unwrap();
    let db = home.path().join("h.db");
    let err = migrate_with(&src, &[&db], false, unreachable_config(home.path())).unwrap_err();
    assert!(
        matches!(err, CliError::Migrate(MigrateError::CloudUnconfirmed)),
        "{err:?}"
    );
    assert!(err.to_string().contains("home network"));
    assert!(!db.exists());
}

#[test]
fn migrate_dry_run_skips_cloud() {
    let (_s, src) = source();
    let home = TempDir::new().unwrap();
    let stub = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    stub.set_nonblocking(true).unwrap();
    let url = format!("http://{}", stub.local_addr().unwrap());
    let token = format!("hpd_{}", "a".repeat(64));
    let file = cloud_config(home.path(), &url, &token, uuid::Uuid::now_v7());
    migrate_with(&src, &[], true, file).unwrap();
    assert_eq!(
        stub.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn migrate_refuses_when_cloud_marker() {
    use common::{cloud_link, device_token, ms_timing, spawn_cloud, sync_service_with};
    use hippocampus::sync::client::SyncClient;
    use tokio_util::sync::CancellationToken;

    let (_s, src) = source();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let data = TempDir::new().unwrap();
    let cloud = rt.block_on(spawn_cloud(data.path()));
    let (id, token) = rt.block_on(device_token(&cloud, "laptop"));
    rt.block_on(async {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("peer.db");
        let storage = Arc::new(SqliteStorage::open(&db).await.unwrap());
        let memory = Arc::new(
            MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
                .await
                .unwrap(),
        );
        let planned = plan(read_agent_k(&src).await.unwrap(), &EnglishCheck::new()).unwrap();
        memory
            .migrate_agent_k(planned, &BlobStore::beside(&db))
            .await
            .unwrap();
        let client = SyncClient::new(&cloud_link(&cloud, id, &token)).unwrap();
        let sync = sync_service_with(memory, storage, client, BlobStore::beside(&db), ms_timing());
        sync.run_cycle(&CancellationToken::new()).await.unwrap();
    });
    let home = TempDir::new().unwrap();
    let url = format!("http://{}", cloud.addr);
    let file = cloud_config(home.path(), &url, &token, id);
    let db = home.path().join("h.db");
    let err = migrate_with(&src, &[&db], false, file).unwrap_err();
    assert!(
        matches!(err, CliError::Migrate(MigrateError::AlreadyMigrated)),
        "{err:?}"
    );
    assert!(!db.exists());
}
