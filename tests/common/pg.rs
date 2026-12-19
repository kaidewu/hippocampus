use std::{collections::hash_map::DefaultHasher, hash::Hasher, time::Duration};

use sqlx::{AssertSqlSafe, ConnectOptions, postgres::PgConnectOptions};
use uuid::Uuid;

pub struct PgSchema {
    name: String,
    admin: PgConnectOptions,
}

impl PgSchema {
    pub async fn create() -> Option<Self> {
        let url = match std::env::var("HIPPOCAMPUS_TEST_PG_URL") {
            Ok(url) => url,
            Err(std::env::VarError::NotPresent) => {
                eprintln!("skipped: no PG");
                return None;
            }
            Err(_) => panic!("HIPPOCAMPUS_TEST_PG_URL is not valid Unicode"),
        };
        let admin = url
            .parse::<PgConnectOptions>()
            .unwrap_or_else(|_| panic!("invalid HIPPOCAMPUS_TEST_PG_URL"))
            .disable_statement_logging();
        let mut conn = admin
            .connect()
            .await
            .unwrap_or_else(|_| panic!("could not connect using HIPPOCAMPUS_TEST_PG_URL"));
        // Only generated hex digits enter the schema identifier; DDL cannot bind it.
        let name = format!("t_{}", Uuid::now_v7().simple());
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {name}")))
            .execute(&mut conn)
            .await
            .unwrap();
        Some(Self { name, admin })
    }

    pub fn options(&self) -> PgConnectOptions {
        self.admin
            .clone()
            .options([("search_path", format!("{},public", self.name))])
    }

    pub fn lock_key(&self) -> i64 {
        let mut hash = DefaultHasher::new();
        hash.write(self.name.as_bytes());
        hash.finish() as i64
    }
}

impl Drop for PgSchema {
    fn drop(&mut self) {
        let admin = self.admin.clone();
        let sql = format!("DROP SCHEMA IF EXISTS {} CASCADE", self.name);
        // Await cleanup on a separate runtime even while the test runtime unwinds.
        let cleanup = std::thread::Builder::new().spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return false;
            };
            runtime.block_on(async {
                let drop_schema = async {
                    let mut conn = admin.connect().await?;
                    sqlx::query(AssertSqlSafe(sql)).execute(&mut conn).await
                };
                matches!(
                    tokio::time::timeout(Duration::from_secs(5), drop_schema).await,
                    Ok(Ok(_))
                )
            })
        });
        if !matches!(cleanup.map(|thread| thread.join()), Ok(Ok(true))) {
            eprintln!("could not drop PostgreSQL test schema {}", self.name);
        }
    }
}
