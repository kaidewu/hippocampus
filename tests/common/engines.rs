use std::sync::Arc;

use hippocampus::storage::{
    CloudAuthStore, Storage,
    postgres::PgStorage,
    sqlite::{Role, SqliteStorage},
};
use tempfile::TempDir;

#[path = "pg.rs"]
pub mod pg;

pub trait StorageAll: Storage + CloudAuthStore {}
impl<T: Storage + CloudAuthStore> StorageAll for T {}

pub trait Engine {
    async fn open_cloud(&self) -> Arc<dyn StorageAll>;
}

pub struct SqliteEngine(pub TempDir);

impl Engine for SqliteEngine {
    async fn open_cloud(&self) -> Arc<dyn StorageAll> {
        Arc::new(
            SqliteStorage::open_with(&self.0.path().join("cloud.db"), Role::Cloud)
                .await
                .unwrap(),
        )
    }
}

pub struct PgEngine(pg::PgSchema);

impl PgEngine {
    pub async fn create() -> Option<Self> {
        pg::PgSchema::create().await.map(Self)
    }

    pub fn options(&self) -> sqlx::postgres::PgConnectOptions {
        self.0.options()
    }
}

impl Engine for PgEngine {
    async fn open_cloud(&self) -> Arc<dyn StorageAll> {
        Arc::new(
            PgStorage::connect_with(self.0.options(), self.0.lock_key())
                .await
                .unwrap(),
        )
    }
}

#[allow(unused_macros)]
macro_rules! both_engines {
    ($body:ident, $sqlite:ident, $pg:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            use $crate::common::engines::{Engine, SqliteEngine};
            let engine = SqliteEngine(tempfile::tempdir().unwrap());
            $body(engine.open_cloud().await).await;
        }

        #[tokio::test]
        #[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
        async fn $pg() {
            use $crate::common::engines::{Engine, PgEngine};
            let Some(engine) = PgEngine::create().await else {
                return;
            };
            $body(engine.open_cloud().await).await;
        }
    };
}

#[allow(unused_imports)]
pub(crate) use both_engines;
