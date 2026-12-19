use std::{collections::BTreeMap, path::Path};

use hippocampus::storage::{StorageError, postgres::PgStorage, sqlite::CLOUD_DEVICE_ID};
use sqlx::sqlite::SqlitePoolOptions;

#[path = "common/pg.rs"]
mod pg;

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct Column {
    name: String,
    data_type: String,
    not_null: bool,
}

type Columns = BTreeMap<String, Vec<Column>>;
type Keys = BTreeMap<String, TableKeys>;

#[derive(Debug, Default, PartialEq, Eq)]
struct TableKeys {
    primary: Vec<String>,
    unique: Vec<Vec<String>>,
}

const FTS_TABLES: [&str; 2] = ["doc_fts", "node_fts"];

#[test]
fn migration_versions_match() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/storage");
    let versions = |engine: &str| {
        let mut versions: Vec<i64> = std::fs::read_dir(root.join(engine).join("migrations"))
            .unwrap_or_else(|error| panic!("cannot list {engine} migrations: {error}"))
            .filter_map(|entry| {
                let name = entry.unwrap().file_name();
                let name = name.to_str().unwrap().strip_suffix(".sql")?;
                let (version, _) = name.split_once('_').unwrap();
                Some(version.parse().unwrap())
            })
            .collect();
        versions.sort_unstable();
        versions
    };
    assert_eq!(versions("sqlite"), versions("postgres"));
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn storage_schemas_match() {
    let Some(schema) = pg::PgSchema::create().await else {
        return;
    };
    let storage = PgStorage::connect_with(schema.options(), schema.lock_key())
        .await
        .unwrap();
    let postgres = storage.pool();
    let sqlite = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./src/storage/sqlite/migrations")
        .run(&sqlite)
        .await
        .unwrap();

    let (sqlite_columns, sqlite_keys) = sqlite_schema(&sqlite).await;
    let (pg_columns, pg_keys) = postgres_schema(postgres).await;
    assert_eq!(sqlite_columns, pg_columns);
    assert_eq!(sqlite_keys, pg_keys);
    assert_vector_size(postgres).await;
    storage.close().await.unwrap();
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn schema_collation_c() {
    let Some(schema) = pg::PgSchema::create().await else {
        return;
    };
    let storage = PgStorage::connect_with(schema.options(), schema.lock_key())
        .await
        .unwrap();
    let columns: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT table_name, column_name, collation_name FROM information_schema.columns
         WHERE table_schema = current_schema() AND data_type = 'text'
           AND column_name IN ('handle', 'name_norm', 'alias_norm', 'hlc', 'updated_hlc',
                               'device_id', 'sha256', 'blob_sha256', 'raw_sha256', 'key', 'field')",
    )
    .fetch_all(storage.pool())
    .await
    .unwrap();
    assert!(!columns.is_empty());
    for (table, name, collation) in columns {
        assert_eq!(collation.as_deref(), Some("C"), "{table}.{name}");
    }
    storage.close().await.unwrap();
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn pg_second_open_locked_until_close() {
    let Some(schema) = pg::PgSchema::create().await else {
        return;
    };
    let storage = PgStorage::connect_with(schema.options(), schema.lock_key())
        .await
        .unwrap();
    assert_eq!(storage.device_id(), CLOUD_DEVICE_ID);
    assert!(matches!(
        PgStorage::connect_with(schema.options(), schema.lock_key()).await,
        Err(StorageError::PostgresLocked { .. })
    ));
    storage.close().await.unwrap();
    PgStorage::connect_with(schema.options(), schema.lock_key())
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
}

async fn sqlite_schema(pool: &sqlx::SqlitePool) -> (Columns, Keys) {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM pragma_table_list WHERE schema = 'main'
           AND type = 'table' AND name NOT IN ('sqlite_schema', '_sqlx_migrations')",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    for table in FTS_TABLES {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_list
                            WHERE schema = 'main' AND type = 'virtual' AND name = ?)",
        )
        .bind(table)
        .fetch_one(pool)
        .await
        .unwrap();
        assert!(exists, "missing SQLite {table}");
    }

    let mut columns = Columns::new();
    let mut keys = Keys::new();
    for table in tables {
        let table_columns: Vec<Column> = sqlx::query_as(
            r#"SELECT name, type AS data_type, ("notnull" OR pk > 0) AS not_null
               FROM pragma_table_xinfo(?) ORDER BY cid"#,
        )
        .bind(&table)
        .fetch_all(pool)
        .await
        .unwrap();
        let table_columns = table_columns
            .into_iter()
            .map(|column| Column {
                data_type: match (column.data_type.as_str(), column.name.as_str()) {
                    ("BLOB", "vector" | "digest") => "bytea",
                    ("BLOB", _) => "uuid",
                    ("INTEGER", _) => "bigint",
                    ("TEXT", _) => "text",
                    (other, _) => panic!("unmapped SQLite type: {other}"),
                }
                .to_owned(),
                ..column
            })
            .collect();
        let primary: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_xinfo(?) WHERE pk > 0 ORDER BY pk")
                .bind(&table)
                .fetch_all(pool)
                .await
                .unwrap();
        let indexes: Vec<String> = sqlx::query_scalar(
            r#"SELECT name FROM pragma_index_list(?) WHERE "unique" AND origin != 'pk'"#,
        )
        .bind(&table)
        .fetch_all(pool)
        .await
        .unwrap();
        let mut table_keys = TableKeys {
            primary,
            unique: Vec::new(),
        };
        for index in indexes {
            let mut unique: Vec<String> =
                sqlx::query_scalar("SELECT name FROM pragma_index_info(?) ORDER BY seqno")
                    .bind(index)
                    .fetch_all(pool)
                    .await
                    .unwrap();
            unique.sort_unstable();
            table_keys.unique.push(unique);
        }
        table_keys.unique.sort_unstable();
        columns.insert(table.clone(), table_columns);
        keys.insert(table, table_keys);
    }
    (columns, keys)
}

async fn postgres_schema(pool: &sqlx::PgPool) -> (Columns, Keys) {
    let rows: Vec<(String, String, String, bool)> = sqlx::query_as(
        "SELECT table_name, column_name, data_type, is_nullable = 'NO'
         FROM information_schema.columns
         JOIN information_schema.tables USING (table_catalog, table_schema, table_name)
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'
           AND table_name <> '_sqlx_migrations'
         ORDER BY table_name, ordinal_position",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut columns = Columns::new();
    for (table, name, data_type, not_null) in rows {
        columns.entry(table).or_default().push(Column {
            name,
            data_type,
            not_null,
        });
    }
    for table in FTS_TABLES {
        assert!(
            columns.remove(table).is_some(),
            "missing PostgreSQL {table}"
        );
    }

    // Include standalone unique indexes as well as constraint-backed indexes.
    let indexes: Vec<(String, bool, Vec<String>)> = sqlx::query_as(
        "SELECT t.relname::text, i.indisprimary, ARRAY(
             SELECT a.attname::text FROM unnest(i.indkey) WITH ORDINALITY AS k(attnum, pos)
             JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum
             WHERE k.pos <= i.indnkeyatts ORDER BY k.pos)
         FROM pg_index i JOIN pg_class t ON t.oid = i.indrelid
         JOIN pg_namespace n ON n.oid = t.relnamespace
         WHERE n.nspname = current_schema() AND i.indisunique",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut keys: Keys = columns
        .keys()
        .map(|table| (table.clone(), TableKeys::default()))
        .collect();
    for (table, primary, mut names) in indexes {
        if let Some(table_keys) = keys.get_mut(&table) {
            if primary {
                table_keys.primary = names;
            } else {
                names.sort_unstable();
                table_keys.unique.push(names);
            }
        }
    }
    for table_keys in keys.values_mut() {
        table_keys.unique.sort_unstable();
    }
    (columns, keys)
}

async fn assert_vector_size(pool: &sqlx::PgPool) {
    let insert = "INSERT INTO embeddings
        (owner_id, chunk, owner, start_char, end_char, content_hash, index_version, vector)
        VALUES ($1, 0, 'node', 0, 0, '', '', $2)";
    for size in [1535, 1537] {
        let result = sqlx::query(insert)
            .bind(uuid::Uuid::now_v7())
            .bind(vec![0_u8; size])
            .execute(pool)
            .await;
        assert!(
            matches!(&result, Err(sqlx::Error::Database(error)) if error.is_check_violation()),
            "expected vector size {size} to violate a CHECK, got {result:?}"
        );
    }
    sqlx::query(insert)
        .bind(uuid::Uuid::now_v7())
        .bind(vec![0_u8; 1536])
        .execute(pool)
        .await
        .unwrap();
}
