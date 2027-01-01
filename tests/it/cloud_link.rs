use crate::agentk_fixture;
use crate::common;
use crate::replica;

use std::io::{self, Cursor};
use std::net::{IpAddr, TcpListener};
use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use common::{TestCloud, cloud_link, device_token, ms_timing, spawn_cloud, sync_service_with};
use hippocampus::cli::admin::{self, AdminCmd, DataDir, TokensCmd};
use hippocampus::cli::cloud::{
    Existing, LinkArgs, choose_existing, link_with, read_password_line, terminal_password,
};
use hippocampus::cli::config::ConfigFile;
use hippocampus::cli::{Cli, CliError};
use hippocampus::domain::well_formed_device;
use hippocampus::schemas::RememberInput;
use hippocampus::schemas::config::Config;
use hippocampus::services::{AuthService, MemoryService, SemanticService};
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::{Role, SqliteStorage};
use hippocampus::storage::{CloudAuthStore, Storage};
use hippocampus::sync::client::SyncClient;
use replica::{Replica, dump_path};
use serde_json::json;
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

struct Rig {
    rt: Runtime,
    cloud: TestCloud,
    home: TempDir,
    _data: TempDir,
}

impl Rig {
    fn new() -> Self {
        let rt = Runtime::new().unwrap();
        let data = tempfile::tempdir().unwrap();
        let cloud = rt.block_on(spawn_cloud(data.path()));
        Self {
            rt,
            cloud,
            home: tempfile::tempdir().unwrap(),
            _data: data,
        }
    }

    fn file(&self) -> ConfigFile {
        ConfigFile::at(self.home.path().join("config.json"))
    }

    fn args(&self) -> LinkArgs {
        LinkArgs {
            url: format!("http://{}", self.cloud.addr),
            name: "laptop".into(),
            password_stdin: true,
            existing: None,
            fingerprint: None,
        }
    }

    fn seed_config(&self, file: &ConfigFile) {
        let config = Config {
            db: Some(self.home.path().join("local.db")),
            ..Config::default()
        };
        file.save(&config).unwrap();
    }

    fn db(&self) -> std::path::PathBuf {
        self.home.path().join("local.db")
    }

    fn seed_local(&self, text: &str, name: &str) {
        self.rt.block_on(async {
            let storage = Arc::new(SqliteStorage::open(&self.db()).await.unwrap());
            let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
                .await
                .unwrap();
            let input: RememberInput = serde_json::from_value(json!({
                "text": text,
                "entities": [{"type": "Person", "name": name, "summary": "Invented."}]
            }))
            .unwrap();
            memory.remember(input, "test").await.unwrap();
            drop(memory);
            storage.close().await;
        });
    }

    fn link(&self, file: &ConfigFile, args: &LinkArgs, password: &str) -> Result<String, CliError> {
        let mut out = Vec::new();
        let choose = |n| choose_existing(n, false, Cursor::new(""), io::sink());
        link_with(
            file,
            args,
            no_dns,
            || Ok(password.to_owned()),
            choose,
            false,
            &mut out,
        )?;
        Ok(String::from_utf8(out).unwrap())
    }
}

fn no_dns(_: &str, _: u16) -> io::Result<Vec<IpAddr>> {
    Err(io::Error::other("no dns in tests"))
}

#[test]
fn link_saves_token_0600() {
    let rig = Rig::new();
    let file = rig.file();
    rig.seed_config(&file);
    let out = rig.link(&file, &rig.args(), &rig.cloud.password).unwrap();
    let config = file.load().unwrap().unwrap();
    let cloud = config.cloud.unwrap();
    assert_eq!(cloud.url, format!("http://{}", rig.cloud.addr));
    assert!(well_formed_device(&cloud.token));
    assert!(out.contains(&format!("linked as {}", cloud.token_id)));
    assert!(!out.contains(&cloud.token));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn link_password_stdin_strips_newline() {
    assert_eq!(read_password_line(Cursor::new("abc\n")).unwrap(), "abc");
    assert_eq!(read_password_line(Cursor::new("abc\r\n")).unwrap(), "abc");
    assert_eq!(read_password_line(Cursor::new("abc")).unwrap(), "abc");
    assert!(read_password_line(Cursor::new("\n")).is_err());
    assert!(read_password_line(Cursor::new("x".repeat(257))).is_err());

    let rig = Rig::new();
    let file = rig.file();
    rig.seed_config(&file);
    let piped = read_password_line(Cursor::new(format!("{}\r\n", rig.cloud.password))).unwrap();
    rig.link(&file, &rig.args(), &piped).unwrap();
    assert!(file.load().unwrap().unwrap().cloud.is_some());
}

#[test]
fn argv_has_no_password_flag() {
    let base = ["hippocampus", "cloud", "link", "http://10.0.0.5:7474"];
    assert!(Cli::try_parse_from(base.iter().chain(&["--password", "x"])).is_err());
    assert!(Cli::try_parse_from(base.iter().chain(&["--password-stdin"])).is_ok());
}

#[test]
fn link_refuses_public_http() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let port = server.local_addr().unwrap().port();
    let home = tempfile::tempdir().unwrap();
    let file = ConfigFile::at(home.path().join("config.json"));
    let args = LinkArgs {
        url: format!("http://cloud.test:{port}"),
        name: "laptop".into(),
        password_stdin: true,
        existing: None,
        fingerprint: None,
    };
    let public = |_: &str, _: u16| Ok(vec!["8.8.8.8".parse().unwrap()]);
    let mut asked = false;
    let result = link_with(
        &file,
        &args,
        public,
        || {
            asked = true;
            Ok("pw".into())
        },
        |_| Ok(Existing::Abort),
        false,
        &mut Vec::new(),
    );
    assert!(matches!(result, Err(CliError::Refused(_))));
    assert!(!asked);
    assert_eq!(
        server.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert!(!file.path().exists());
}

#[test]
fn link_non_tty_without_flag_errors() {
    let rig = Rig::new();
    let file = rig.file();
    rig.seed_config(&file);
    rig.seed_local("Planted basil by the fence.", "Basil Keeper");
    let before = std::fs::read(file.path()).unwrap();
    let err = rig
        .link(&file, &rig.args(), &rig.cloud.password)
        .unwrap_err();
    assert!(matches!(&err, CliError::Link(m) if m.contains("--existing merge|replace|abort")));
    assert_eq!(std::fs::read(file.path()).unwrap(), before);
}

#[test]
fn link_refuses_already_linked() {
    let rig = Rig::new();
    let file = rig.file();
    rig.seed_config(&file);
    rig.link(&file, &rig.args(), &rig.cloud.password).unwrap();
    let before = std::fs::read(file.path()).unwrap();
    let err = rig
        .link(&file, &rig.args(), &rig.cloud.password)
        .unwrap_err();
    assert!(matches!(err, CliError::AlreadyLinked(_)));
    assert!(err.to_string().contains("hippocampus cloud relink <url>"));
    assert_eq!(std::fs::read(file.path()).unwrap(), before);
}

#[test]
fn link_wrong_password_leaves_config_untouched() {
    let rig = Rig::new();
    let file = rig.file();
    rig.seed_config(&file);
    let before = std::fs::read(file.path()).unwrap();
    let err = rig
        .link(&file, &rig.args(), "AAAAA-BBBBB-CCCCC-DDDDD-EEEEE-FFFFF")
        .unwrap_err();
    assert_eq!(err.to_string(), "wrong admin password");
    assert_eq!(std::fs::read(file.path()).unwrap(), before);
}

#[test]
fn link_no_terminal_message() {
    let err = terminal_password(|| Err(io::Error::other("Device not configured"))).unwrap_err();
    assert!(matches!(err, CliError::NoTerminal));
    assert!(err.to_string().contains("--password-stdin"));
    assert_eq!(terminal_password(|| Ok("pw".into())).unwrap(), "pw");
}

fn seeded_data_dir(rt: &Runtime, data: &Path) -> (String, uuid::Uuid) {
    rt.block_on(async {
        let storage = Arc::new(
            SqliteStorage::open_with(&data.join("hippocampus.db"), Role::Cloud)
                .await
                .unwrap(),
        );
        let store: Arc<dyn CloudAuthStore> = storage;
        let auth = AuthService::new(store).unwrap();
        let password = auth.ensure().await.unwrap().unwrap().grouped();
        let issued = auth.link(&password, "tablet").await.unwrap();
        (password, issued.token_id)
    })
}

fn data_dir(path: &Path) -> DataDir {
    DataDir {
        data_dir: path.to_path_buf(),
        database_url: None,
    }
}

#[test]
fn admin_reset_prints_password_stdout() {
    let rt = Runtime::new().unwrap();
    let data = tempfile::tempdir().unwrap();
    let (old, _) = seeded_data_dir(&rt, data.path());
    let mut out = Vec::new();
    admin::run_with(AdminCmd::ResetPassword(data_dir(data.path())), &mut out).unwrap();
    let printed = String::from_utf8(out).unwrap();
    let printed = printed.trim();
    assert_ne!(printed, old);
    rt.block_on(async {
        let storage = SqliteStorage::open_with(&data.path().join("hippocampus.db"), Role::Cloud)
            .await
            .unwrap();
        let store: Arc<dyn CloudAuthStore> = Arc::new(storage);
        let auth = AuthService::new(store).unwrap();
        assert!(auth.link(printed, "x").await.is_ok());
        assert!(auth.link(&old, "x").await.is_err());
    });
}

#[test]
fn admin_commands_fail_while_locked() {
    let rt = Runtime::new().unwrap();
    let data = tempfile::tempdir().unwrap();
    let held = rt
        .block_on(SqliteStorage::open_with(
            &data.path().join("hippocampus.db"),
            Role::Cloud,
        ))
        .unwrap();
    let err = admin::run_with(
        AdminCmd::ResetPassword(data_dir(data.path())),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(matches!(err, CliError::CloudRunning(_)));
    assert!(err.to_string().contains("stop it first"));
    drop(held);
}

#[test]
fn admin_tokens_list_and_revoke() {
    let rt = Runtime::new().unwrap();
    let data = tempfile::tempdir().unwrap();
    let (_, token_id) = seeded_data_dir(&rt, data.path());
    let list = |out: &mut Vec<u8>| {
        admin::run_with(
            AdminCmd::Tokens(TokensCmd::List(data_dir(data.path()))),
            out,
        )
        .unwrap();
    };
    let mut out = Vec::new();
    list(&mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains(&token_id.to_string()) && text.contains("tablet"));
    assert!(text.contains("revoked -"));
    assert!(!text.contains("hpd_") && !text.contains("$argon2"));

    let revoke = TokensCmd::Revoke {
        token_id,
        dir: data_dir(data.path()),
    };
    admin::run_with(AdminCmd::Tokens(revoke), &mut Vec::new()).unwrap();
    let mut out = Vec::new();
    list(&mut out);
    assert!(!String::from_utf8(out).unwrap().contains("revoked -"));
}

impl Rig {
    fn seed_cloud(&self, count: usize) -> Replica {
        self.rt.block_on(async {
            let r = Replica::open().await;
            for i in 0..count {
                r.remember(json!({
                    "text": format!("Cloud note {i} about tea."),
                    "entities": [{"type": "Person", "name": format!("Cloud Guest {i}"), "summary": "Invented."}]
                }))
                .await;
            }
            self.push(&r).await;
            r
        })
    }

    async fn push(&self, r: &Replica) {
        let (id, token) = device_token(&self.cloud, "seed").await;
        let client = SyncClient::new(&cloud_link(&self.cloud, id, &token)).unwrap();
        let sync = sync_service_with(
            r.memory.clone(),
            r.storage.clone(),
            client,
            BlobStore::beside(&r.path),
            ms_timing(),
        );
        sync.run_cycle(&CancellationToken::new()).await.unwrap();
    }

    fn cloud_head(&self) -> i64 {
        self.rt.block_on(self.cloud.storage.changes_head()).unwrap()
    }

    fn dump(&self, path: &Path) -> String {
        self.rt.block_on(dump_path(path))
    }

    fn local_state(&self) -> (String, i64, u64) {
        self.rt.block_on(async {
            let s = SqliteStorage::open(&self.db()).await.unwrap();
            let state = (
                s.device_id().to_owned(),
                s.pull_cursor().await.unwrap(),
                s.pending_count().await.unwrap(),
            );
            s.close().await;
            state
        })
    }

    fn link_with_choice(
        &self,
        file: &ConfigFile,
        existing: Option<Existing>,
        asked: &mut bool,
    ) -> Result<String, CliError> {
        let args = LinkArgs {
            existing,
            ..self.args()
        };
        let mut out = Vec::new();
        let password = self.cloud.password.clone();
        link_with(
            file,
            &args,
            no_dns,
            || {
                *asked = true;
                Ok(password)
            },
            |_| Ok(Existing::Abort),
            false,
            &mut out,
        )?;
        Ok(String::from_utf8(out).unwrap())
    }
}

#[test]
fn link_empty_bootstraps_with_progress() {
    let rig = Rig::new();
    let _cloud_dev = rig.seed_cloud(3);
    let file = rig.file();
    rig.seed_config(&file);
    let mut asked = false;
    let out = rig
        .link_with_choice(&file, Some(Existing::Replace), &mut asked)
        .unwrap();
    assert!(asked);
    assert!(out.lines().any(|l| l.starts_with("changes ")), "{out}");
    assert!(out.contains("bootstrap complete: pulled"), "{out}");
    assert!(out.contains("linked as"), "{out}");
    let (_, cursor, pending) = rig.local_state();
    assert!(cursor > 0);
    assert_eq!(cursor, rig.cloud_head());
    assert_eq!(pending, 0);
    assert!(rig.dump(&rig.db()).contains("Cloud Guest 2"));
    assert!(!rig.home.path().join("backups").exists());
}

#[test]
fn link_merge() {
    let rig = Rig::new();
    let _cloud_dev = rig.seed_cloud(2);
    let file = rig.file();
    rig.seed_config(&file);
    rig.seed_local("Planted basil by the fence.", "Basil Keeper");
    let head = rig.cloud_head();
    let mut asked = false;
    let out = rig
        .link_with_choice(&file, Some(Existing::Merge), &mut asked)
        .unwrap();
    assert!(out.lines().any(|l| l.starts_with("pushed ")), "{out}");
    let (_, cursor, pending) = rig.local_state();
    assert_eq!((cursor, pending), (rig.cloud_head(), 0));
    assert!(rig.cloud_head() > head);
    assert!(
        rig.dump(&rig.cloud.dir.join("h.db"))
            .contains("Basil Keeper")
    );
    assert!(rig.dump(&rig.db()).contains("Cloud Guest 1"));
    assert!(rig.dump(&rig.db()).contains("Basil Keeper"));
    assert!(file.load().unwrap().unwrap().cloud.is_some());
}

#[test]
fn link_replace_backs_up_and_resets() {
    let rig = Rig::new();
    let _cloud_dev = rig.seed_cloud(2);
    let file = rig.file();
    rig.seed_config(&file);
    rig.seed_local("Planted basil by the fence.", "Basil Keeper");
    let blobs = rig.home.path().join("blobs");
    std::fs::create_dir(&blobs).unwrap();
    std::fs::write(blobs.join("aa"), b"invented blob bytes").unwrap();
    let old_dump = rig.dump(&rig.db());
    let (old_device, _, old_pending) = rig.local_state();
    assert!(old_pending > 0);

    let mut asked = false;
    rig.link_with_choice(&file, Some(Existing::Replace), &mut asked)
        .unwrap();

    let backups = rig.home.path().join("backups");
    let mut names: Vec<String> = std::fs::read_dir(&backups)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names.len(), 2, "{names:?}");
    for (name, ext) in names.iter().zip(["blobs", "db"]) {
        let ts = name
            .strip_prefix("local-pre-link-")
            .and_then(|r| r.strip_suffix(&format!(".{ext}")))
            .unwrap_or_else(|| panic!("{name}"));
        assert!(
            ts.len() == 16 && ts.ends_with('Z') && ts.as_bytes()[8] == b'T',
            "{ts}"
        );
    }
    let backup_db = backups.join(&names[1]);
    assert_eq!(rig.dump(&backup_db), old_dump);
    assert_eq!(
        std::fs::read(backups.join(&names[0]).join("aa")).unwrap(),
        b"invented blob bytes"
    );
    assert!(!blobs.join("aa").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&backups), 0o700);
        assert_eq!(mode(&backup_db), 0o600);
    }

    let new_dump = rig.dump(&rig.db());
    assert!(!new_dump.contains("Basil Keeper"));
    assert!(new_dump.contains("Cloud Guest 1"));
    let (device, cursor, pending) = rig.local_state();
    assert_ne!(device, old_device);
    assert_eq!((cursor, pending), (rig.cloud_head(), 0));
}

#[test]
fn link_abort_changes_nothing() {
    let rig = Rig::new();
    rig.seed_config(&rig.file());
    rig.seed_local("Planted basil by the fence.", "Basil Keeper");
    let file = rig.file();
    let config = std::fs::read(file.path()).unwrap();
    let dump = rig.dump(&rig.db());
    let state = rig.local_state();
    for existing in [Some(Existing::Abort), None] {
        let mut asked = false;
        let args = LinkArgs {
            existing,
            ..rig.args()
        };
        let mut out = Vec::new();
        link_with(
            &file,
            &args,
            no_dns,
            || {
                asked = true;
                Ok(rig.cloud.password.clone())
            },
            |n| {
                assert!(n > 0);
                Ok(Existing::Abort)
            },
            false,
            &mut out,
        )
        .unwrap();
        assert!(!asked);
        assert!(String::from_utf8(out).unwrap().contains("link aborted"));
        assert_eq!(std::fs::read(file.path()).unwrap(), config);
        assert_eq!(rig.dump(&rig.db()), dump);
        assert_eq!(rig.local_state(), state);
        assert!(!rig.home.path().join("backups").exists());
    }
}

#[test]
fn link_refuses_when_locked() {
    let rig = Rig::new();
    let file = rig.file();
    rig.seed_config(&file);
    let held = rig.rt.block_on(SqliteStorage::open(&rig.db())).unwrap();
    let before = std::fs::read(file.path()).unwrap();
    let mut asked = false;
    let err = rig
        .link_with_choice(&file, Some(Existing::Merge), &mut asked)
        .unwrap_err();
    assert!(matches!(err, CliError::ServiceRunning));
    assert!(!asked);
    assert_eq!(std::fs::read(file.path()).unwrap(), before);
    drop(held);
}

#[test]
fn merge_refused_when_both_migrated() {
    let rig = Rig::new();
    let file = rig.file();
    rig.seed_config(&file);
    let src = rig.rt.block_on(agentk_fixture::build(rig.home.path()));
    let cloud_side = rig.rt.block_on(async {
        let r = Replica::open().await;
        migrate_into(&r.memory, &r.path, &src).await;
        rig.push(&r).await;
        r
    });
    let storage = rig.rt.block_on(SqliteStorage::open(&rig.db())).unwrap();
    let memory = rig
        .rt
        .block_on(MemoryService::open(
            Arc::new(storage),
            Arc::new(SemanticService::off()),
        ))
        .unwrap();
    rig.rt.block_on(migrate_into(&memory, &rig.db(), &src));
    drop(memory);
    let mut asked = false;
    let err = rig
        .link_with_choice(&file, Some(Existing::Merge), &mut asked)
        .unwrap_err();
    assert!(
        matches!(&err, CliError::Link(m) if m.contains("both this device and the cloud") && m.contains("--existing replace")),
        "{err}"
    );
    assert!(file.load().unwrap().unwrap().cloud.is_none());
    drop(cloud_side);
}

async fn migrate_into(memory: &MemoryService, db: &Path, src: &Path) {
    use hippocampus::domain::EnglishCheck;
    use hippocampus::services::migrate::{plan, read_agent_k};
    let planned = plan(read_agent_k(src).await.unwrap(), &EnglishCheck::new()).unwrap();
    memory
        .migrate_agent_k(planned, &BlobStore::beside(db))
        .await
        .unwrap();
}
