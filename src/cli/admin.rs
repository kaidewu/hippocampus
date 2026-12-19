use std::io::{self, Write};
use std::path::PathBuf;

use clap::{Args, Subcommand};
use uuid::Uuid;

use super::CliError;
use super::serve::{cloud_engine, open_cloud};
use crate::services::AuthService;
use crate::storage::StorageError;

#[derive(Debug, Args)]
pub struct DataDir {
    #[arg(long)]
    pub data_dir: PathBuf,
    #[arg(long, env = "HIPPOCAMPUS_DATABASE_URL", hide_env_values = true)]
    pub database_url: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum AdminCmd {
    /// Replace the admin password and print the new one.
    ResetPassword(DataDir),
    /// List or revoke device tokens.
    #[command(subcommand)]
    Tokens(TokensCmd),
}

#[derive(Debug, Subcommand)]
pub enum TokensCmd {
    List(DataDir),
    Revoke {
        token_id: Uuid,
        #[command(flatten)]
        dir: DataDir,
    },
}

pub fn run(cmd: AdminCmd) -> Result<(), CliError> {
    run_with(cmd, &mut io::stdout().lock())
}

pub fn run_with(cmd: AdminCmd, out: &mut impl Write) -> Result<(), CliError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(execute(cmd, out))
}

async fn execute(cmd: AdminCmd, out: &mut impl Write) -> Result<(), CliError> {
    match cmd {
        AdminCmd::ResetPassword(dir) => {
            let auth = open_auth(&dir).await?;
            let password = auth.reset().await?;
            writeln!(out, "{}", password.grouped())?;
        }
        AdminCmd::Tokens(TokensCmd::List(dir)) => {
            let auth = open_auth(&dir).await?;
            for row in auth.list().await? {
                let revoked = row
                    .revoked_at
                    .map_or_else(|| "-".to_owned(), |ms| ms.to_string());
                writeln!(
                    out,
                    "{}\t{}\tcreated {}\trevoked {}",
                    row.token_id, row.name, row.created_at, revoked
                )?;
            }
        }
        AdminCmd::Tokens(TokensCmd::Revoke { token_id, dir }) => {
            let auth = open_auth(&dir).await?;
            auth.revoke(token_id).await?;
            writeln!(out, "revoked {token_id}")?;
        }
    }
    Ok(())
}

async fn open_auth(dir: &DataDir) -> Result<AuthService, CliError> {
    let engine = cloud_engine(dir.database_url.as_deref(), &dir.data_dir)?;
    let stores = open_cloud(&engine, &dir.data_dir)
        .await
        .map_err(|e| match e {
            CliError::Storage(StorageError::Locked { path }) => {
                CliError::CloudRunning(path.display().to_string())
            }
            CliError::Storage(StorageError::PostgresLocked { label }) => {
                CliError::CloudRunning(label)
            }
            other => other,
        })?;
    Ok(AuthService::new(stores.auth)?)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use sqlx::{AssertSqlSafe, ConnectOptions, postgres::PgConnectOptions};

    use super::*;
    use crate::storage::postgres::PgStorage;

    static PG_LOCK: Mutex<()> = Mutex::new(());

    struct Schema {
        name: String,
        admin: PgConnectOptions,
    }

    impl Schema {
        fn create(rt: &tokio::runtime::Runtime) -> Option<Self> {
            let url = std::env::var("HIPPOCAMPUS_TEST_PG_URL").ok()?;
            let admin: PgConnectOptions = url.parse().ok()?;
            let name = format!("t_{}", Uuid::now_v7().simple());
            let ddl = format!("CREATE SCHEMA {name}");
            rt.block_on(async {
                let mut conn = admin.connect().await.unwrap();
                sqlx::query(AssertSqlSafe(ddl))
                    .execute(&mut conn)
                    .await
                    .unwrap();
            });
            Some(Self { name, admin })
        }

        fn options(&self) -> PgConnectOptions {
            self.admin
                .clone()
                .options([("search_path", format!("{},public", self.name))])
        }

        fn url(&self) -> String {
            let base = std::env::var("HIPPOCAMPUS_TEST_PG_URL").unwrap();
            format!("{base}?options=-csearch_path%3D{},public", self.name)
        }

        fn drop_schema(&self, rt: &tokio::runtime::Runtime) {
            let ddl = format!("DROP SCHEMA IF EXISTS {} CASCADE", self.name);
            rt.block_on(async {
                let mut conn = self.admin.connect().await.unwrap();
                let _ = sqlx::query(AssertSqlSafe(ddl)).execute(&mut conn).await;
            });
        }
    }

    fn dir(data: &Path, url: String) -> DataDir {
        DataDir {
            data_dir: data.to_path_buf(),
            database_url: Some(url),
        }
    }

    #[test]
    #[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
    fn admin_reset_password_pg() {
        let _guard = PG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let Some(schema) = Schema::create(&rt) else {
            return;
        };
        let data = tempfile::tempdir().unwrap();
        let mut out = Vec::new();
        run_with(
            AdminCmd::ResetPassword(dir(data.path(), schema.url())),
            &mut out,
        )
        .unwrap();
        let password = String::from_utf8(out).unwrap();
        assert!(!data.path().join("hippocampus.db").exists());
        rt.block_on(async {
            let pg = Arc::new(PgStorage::connect(schema.options()).await.unwrap());
            let store: Arc<dyn crate::storage::CloudAuthStore> = pg.clone();
            let auth = AuthService::new(store).unwrap();
            auth.link(password.trim(), "laptop").await.unwrap();
            pg.close().await.unwrap();
        });
        schema.drop_schema(&rt);
    }

    #[test]
    #[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
    fn admin_reports_running_pg() {
        let _guard = PG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let Some(schema) = Schema::create(&rt) else {
            return;
        };
        let data = tempfile::tempdir().unwrap();
        let held = rt.block_on(PgStorage::connect(schema.options())).unwrap();
        let err = run_with(
            AdminCmd::ResetPassword(dir(data.path(), schema.url())),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(matches!(err, CliError::CloudRunning(_)), "{err}");
        assert!(err.to_string().contains("stop it first"));
        rt.block_on(crate::storage::Storage::close(&held));
        schema.drop_schema(&rt);
    }
}
