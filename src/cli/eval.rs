use std::collections::hash_map::DefaultHasher;
use std::fmt::Write as _;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Args;
use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, ConnectOptions};
use tempfile::TempDir;
use uuid::Uuid;

use super::CliError;
use super::config::{ConfigFile, default_model_dir, write_private_file};
use crate::recall::eval::K;
use crate::recall::{EmbeddingEngine, ModelManager};
use crate::schemas::eval::{LegsFile, QueryLegs, REPORT_VERSION, ReportWithLegs, content_sha256};
use crate::schemas::{
    CorpusFile, EvalEngine, EvalFile, EvalReport, Metrics, Regression, SemanticState,
};
use crate::services::eval::compare_parity;
use crate::services::{EvalError, EvalMeta, EvalService, check_identity};
use crate::storage::postgres::PgStorage;
use crate::storage::sqlite::SqliteStorage;
use crate::storage::{Storage, StorageError};

#[derive(Debug, Args)]
pub struct EvalArgs {
    /// YAML query file.
    #[arg(long)]
    pub queries: PathBuf,
    /// Seed a temporary database from a YAML corpus instead of snapshotting a real one.
    #[arg(long, conflicts_with = "db")]
    pub corpus: Option<PathBuf>,
    /// Database to snapshot (default: the configured service database).
    #[arg(long)]
    pub db: Option<PathBuf>,
    #[arg(long, value_enum, default_value = "sqlite")]
    pub engine: EvalEngine,
    /// Baseline report (default: beside the query file, `<stem>.baseline.json`).
    #[arg(long)]
    pub baseline: Option<PathBuf>,
    /// Write the baseline after the run without comparing.
    #[arg(long)]
    pub record: bool,
    /// Also write the report as JSON.
    #[arg(long)]
    pub json: Option<PathBuf>,
    /// Defaults to the configured model directory.
    #[arg(long)]
    pub model_dir: Option<PathBuf>,
    /// PostgreSQL URL for `--engine pg` (loads the corpus into a throwaway schema).
    #[arg(long, env = "HIPPOCAMPUS_DATABASE_URL", hide_env_values = true)]
    pub database_url: Option<String>,
    /// SQLite report (written with `--corpus --json`) to hold this run to the parity gate.
    #[arg(long)]
    pub compare: Option<PathBuf>,
}

pub enum Status<'a> {
    NoBaseline,
    Recorded(&'a Path),
    Compared { path: &'a Path, index_changed: bool },
}

pub fn private_tempdir() -> std::io::Result<TempDir> {
    private_tempdir_with("hippocampus-eval-")
}

pub fn private_tempdir_with(prefix: &str) -> std::io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

pub fn default_baseline(queries: &Path) -> PathBuf {
    let stem = queries.file_stem().unwrap_or_default().to_string_lossy();
    queries.with_file_name(format!("{stem}.baseline.json"))
}

pub fn inside_repository(path: &Path) -> bool {
    let absolute = path
        .canonicalize()
        .or_else(|_| {
            let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
            let name = path.file_name().unwrap_or_default();
            parent
                .unwrap_or(Path::new("."))
                .canonicalize()
                .map(|p| p.join(name))
        })
        .unwrap_or_else(|_| path.to_path_buf());
    absolute
        .ancestors()
        .skip(1)
        .any(|dir| dir.join(".git").exists())
}

fn cell(v: Option<f64>) -> String {
    v.map_or_else(|| "-".to_owned(), |v| format!("{v:.3}"))
}

fn row(out: &mut String, name: &str, m: &Metrics) {
    let [visible, detail, median, max] = m.output.as_ref().map_or_else(
        || std::array::from_fn(|_| "-".to_owned()),
        |o| {
            [
                format!("{}/{}", o.visible, o.targets),
                format!("{}/{}", o.detail, o.targets),
                o.median_chars.to_string(),
                o.max_chars.to_string(),
            ]
        },
    );
    let _ = writeln!(
        out,
        "{name:<12}{:>5}{:>11}{:>11}{:>10}{:>10}{visible:>10}{detail:>10}{median:>8}{max:>8}",
        m.queries,
        cell(m.node_r10),
        cell(m.doc_r10),
        cell(m.node_mrr),
        cell(m.doc_mrr)
    );
}

fn as_of_date(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map_or_else(|| "?".to_owned(), |t| t.format("%Y-%m-%d").to_string())
}

pub fn report_text(report: &EvalReport, regressions: &[Regression], status: Status) -> String {
    let engine = match report.engine {
        EvalEngine::Sqlite => "sqlite",
        EvalEngine::Pg => "pg",
    };
    let c = &report.counts;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "eval · {engine} · {} queries · {} nodes · {} documents · semantic on · as_of {}",
        c.queries,
        c.nodes,
        c.documents,
        as_of_date(report.as_of_ms)
    );
    let _ = writeln!(
        out,
        "{:<12}{:>5}{:>11}{:>11}{:>10}{:>10}{:>10}{:>10}{:>8}{:>8}",
        "group",
        "n",
        "node R@10",
        "doc R@10",
        "node MRR",
        "doc MRR",
        "visible",
        "detail",
        "median",
        "max"
    );
    row(&mut out, "overall", &report.overall);
    for (cat, m) in &report.by_category {
        row(&mut out, cat.label(), m);
    }
    for (lang, m) in &report.by_lang {
        row(&mut out, &format!("lang {lang}"), m);
    }
    let missed: Vec<&str> = report
        .queries
        .iter()
        .filter(|q| {
            q.node_ranks
                .iter()
                .chain(&q.doc_ranks)
                .any(|r| r.is_none_or(|r| r > K))
        })
        .map(|q| q.id.as_str())
        .collect();
    if !missed.is_empty() {
        let _ = writeln!(out, "missed@{K}: {}", missed.join(", "));
    }
    for r in regressions {
        let _ = writeln!(
            out,
            "regressed: {} {} {:.3} -> {:.3} ({:+.3})",
            r.group,
            r.metric,
            r.baseline,
            r.current,
            r.current - r.baseline
        );
    }
    match status {
        Status::NoBaseline => {}
        Status::Recorded(path) => {
            let _ = writeln!(out, "baseline recorded: {}", path.display());
        }
        Status::Compared {
            path,
            index_changed,
        } => {
            if index_changed {
                let _ = writeln!(out, "note: index version changed since the baseline");
            }
            let _ = writeln!(
                out,
                "baseline: compared {} · {} regressions",
                path.display(),
                regressions.len()
            );
        }
    }
    out
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> EvalError + '_ {
    move |source| EvalError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn parse_err(file: &'static str, e: &yaml_serde::Error) -> EvalError {
    let message = match e.location() {
        Some(at) => format!(
            "invalid structure at line {}, column {}",
            at.line(),
            at.column()
        ),
        None => "invalid structure".to_owned(),
    };
    EvalError::Parse { file, message }
}

fn load_baseline(path: &Path) -> Result<Option<EvalReport>, EvalError> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(path)(e)),
    };
    let parse = |e: serde_json::Error| EvalError::Parse {
        file: "baseline",
        message: format!("invalid JSON at line {}, column {}", e.line(), e.column()),
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(parse)?;
    if let Some(v) = value.get("v").and_then(serde_json::Value::as_u64)
        && v != u64::from(REPORT_VERSION)
    {
        return Err(EvalError::BaselineVersion(
            u8::try_from(v).unwrap_or(u8::MAX),
        ));
    }
    serde_json::from_value(value).map(Some).map_err(parse)
}

fn save_report(path: &Path, report: &EvalReport, legs: &[QueryLegs]) -> Result<(), CliError> {
    let mut bytes = serde_json::to_vec_pretty(&ReportWithLegs { report, legs })?;
    bytes.push(b'\n');
    write_private_file(path, &bytes).map_err(io_err(path))?;
    Ok(())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn run(args: EvalArgs) -> Result<(), CliError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(execute(args))
}

enum Backend {
    Sqlite(Arc<SqliteStorage>, TempDir),
    Pg(Arc<PgStorage>, Box<PgSchema>),
}

impl Backend {
    fn storage(&self) -> Arc<dyn Storage> {
        match self {
            Self::Sqlite(s, _) => s.clone(),
            Self::Pg(s, _) => s.clone(),
        }
    }

    async fn close(self) {
        match self {
            Self::Sqlite(storage, tmp) => {
                storage.close().await;
                drop(tmp);
            }
            Self::Pg(storage, schema) => {
                let _ = storage.close().await;
                schema.drop_schema().await;
            }
        }
    }
}

struct PgSchema {
    name: String,
    admin: PgConnectOptions,
}

impl PgSchema {
    async fn create(url: &str) -> Result<(Self, PgConnectOptions, i64), CliError> {
        let admin = url
            .parse::<PgConnectOptions>()
            .map_err(|_| CliError::InvalidDatabaseUrl)?
            .disable_statement_logging();
        let mut conn = admin.connect().await.map_err(StorageError::from)?;
        let name = format!("eval_{}", Uuid::now_v7().simple());
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {name}")))
            .execute(&mut conn)
            .await
            .map_err(StorageError::from)?;
        let mut hash = DefaultHasher::new();
        hash.write(name.as_bytes());
        let options = admin
            .clone()
            .options([("search_path", format!("{name},public"))]);
        Ok((Self { name, admin }, options, hash.finish() as i64))
    }

    async fn drop_schema(self) {
        let sql = format!("DROP SCHEMA IF EXISTS {} CASCADE", self.name);
        let dropped = async {
            let mut conn = self.admin.connect().await?;
            sqlx::query(AssertSqlSafe(sql)).execute(&mut conn).await
        };
        if dropped.await.is_err() {
            eprintln!("could not drop eval schema {}", self.name);
        }
    }
}

async fn open_pg(url: &str) -> Result<Backend, CliError> {
    let (schema, options, lock_key) = PgSchema::create(url).await?;
    match PgStorage::connect_with(options, lock_key).await {
        Ok(storage) => Ok(Backend::Pg(Arc::new(storage), Box::new(schema))),
        Err(e) => {
            schema.drop_schema().await;
            Err(e.into())
        }
    }
}

fn pg_url(args: &EvalArgs) -> Result<Option<&str>, EvalError> {
    if args.engine != EvalEngine::Pg {
        return Ok(None);
    }
    if args.corpus.is_none() {
        return Err(EvalError::PgNeedsCorpus);
    }
    args.database_url
        .as_deref()
        .map(Some)
        .ok_or(EvalError::DatabaseUrlMissing)
}

fn compare(path: &Path, report: &EvalReport, legs: &[QueryLegs]) -> Result<(), CliError> {
    let bytes = std::fs::read(path).map_err(io_err(path))?;
    let invalid = |e: serde_json::Error| EvalError::Parse {
        file: "compare",
        message: format!("invalid JSON at line {}, column {}", e.line(), e.column()),
    };
    let other: EvalReport = serde_json::from_slice(&bytes).map_err(invalid)?;
    let other_legs: LegsFile = serde_json::from_slice(&bytes).map_err(invalid)?;
    let n = compare_parity((&other, &other_legs.legs), (report, legs))?;
    println!(
        "parity: vector legs identical · fts overlap@{K} {:.3} · node R@{K} delta {:.3} · doc R@{K} delta {:.3}",
        n.fts_overlap, n.node_delta, n.doc_delta
    );
    Ok(())
}

async fn execute(args: EvalArgs) -> Result<(), CliError> {
    let pg_url = pg_url(&args)?;
    let queries_bytes = std::fs::read(&args.queries).map_err(io_err(&args.queries))?;
    let file = EvalFile::parse(&queries_bytes).map_err(|e| parse_err("queries", &e))?;
    if let Some((id, what)) = file.check().into_iter().next() {
        return Err(EvalError::Query { id, what }.into());
    }
    let corpus = match &args.corpus {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(io_err(path))?;
            let corpus = CorpusFile::parse(&bytes).map_err(|e| parse_err("corpus", &e))?;
            if let Some((entry, what)) = corpus.check().into_iter().next() {
                return Err(EvalError::Corpus { entry, what }.into());
            }
            Some((corpus, content_sha256(&bytes)))
        }
        None => None,
    };
    let baseline_path = args
        .baseline
        .clone()
        .unwrap_or_else(|| default_baseline(&args.queries));
    if corpus.is_none() && (inside_repository(&args.queries) || inside_repository(&baseline_path)) {
        return Err(EvalError::InsideRepository.into());
    }
    let baseline = match args.record || pg_url.is_some() {
        true => None,
        false => load_baseline(&baseline_path)?,
    };

    let model_dir = match &args.model_dir {
        Some(dir) => dir.clone(),
        None => default_model_dir(&ConfigFile::default_location()?)?,
    };
    let paths = ModelManager::new(model_dir).verify()?;
    let engine = Arc::new(EmbeddingEngine::load(&paths)?);

    let backend = match pg_url {
        Some(url) => open_pg(url).await?,
        None => open_sqlite(&args, corpus.is_some()).await?,
    };
    let meta = EvalMeta {
        engine: args.engine,
        queries_sha256: content_sha256(&queries_bytes),
        corpus_sha256: corpus.as_ref().map(|(_, hash)| hash.clone()),
    };
    let as_of = corpus
        .as_ref()
        .and_then(|(c, _)| c.as_of_ms())
        .or_else(|| baseline.as_ref().map(|b| b.as_of_ms))
        .unwrap_or_else(now_ms);
    let with_legs = corpus.is_some();
    let corpus = corpus.map(|(c, _)| c);
    let outcome = evaluate(
        &file,
        corpus,
        backend.storage(),
        engine,
        as_of,
        meta,
        with_legs,
    )
    .await;
    backend.close().await;
    let (report, legs) = outcome?;
    if let Some(path) = &args.json {
        save_report(path, &report, &legs)?;
    }
    if let Some(path) = &args.compare {
        compare(path, &report, &legs)?;
    }
    match pg_url {
        Some(_) => {
            print!("{}", report_text(&report, &[], Status::NoBaseline));
            Ok(())
        }
        None => finish(&baseline_path, args.record, baseline, report),
    }
}

async fn open_sqlite(args: &EvalArgs, seeded: bool) -> Result<Backend, CliError> {
    let tmp = private_tempdir()?;
    let copy = tmp.path().join("eval.db");
    let storage = match seeded {
        true => SqliteStorage::open(&copy).await?,
        false => {
            let db = match &args.db {
                Some(db) => db.clone(),
                None => ConfigFile::default_location()?
                    .load_or_default()?
                    .db_path()?,
            };
            SqliteStorage::snapshot(&db, &copy).await?
        }
    };
    Ok(Backend::Sqlite(Arc::new(storage), tmp))
}

async fn evaluate(
    file: &EvalFile,
    corpus: Option<CorpusFile>,
    storage: Arc<dyn Storage>,
    engine: Arc<EmbeddingEngine>,
    as_of_ms: i64,
    meta: EvalMeta,
    with_legs: bool,
) -> Result<(EvalReport, Vec<QueryLegs>), CliError> {
    let keys = match corpus {
        Some(corpus) => EvalService::seed(&storage, corpus).await?,
        None => Default::default(),
    };
    let mut service = EvalService::open(storage, Some(engine)).await?;
    if with_legs {
        service = service.with_legs();
    }
    let mut run = service.run(file, &keys, as_of_ms).await?;
    if run.semantic != SemanticState::On {
        return Err(EvalError::SemanticOff.into());
    }
    let legs = std::mem::take(&mut run.legs);
    Ok((service.report(run, meta), legs))
}

fn finish(
    path: &Path,
    record: bool,
    baseline: Option<EvalReport>,
    report: EvalReport,
) -> Result<(), CliError> {
    let Some(base) = baseline.filter(|_| !record) else {
        save_report(path, &report, &[])?;
        print!("{}", report_text(&report, &[], Status::Recorded(path)));
        return Ok(());
    };
    check_identity(&base, &report)?;
    let regressions = crate::recall::eval::regressions(&base, &report);
    let status = Status::Compared {
        path,
        index_changed: base.index_version != report.index_version,
    };
    print!("{}", report_text(&report, &regressions, status));
    match regressions.len() {
        0 => Ok(()),
        n => Err(CliError::Regressed(n)),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::schemas::{EvalCategory, EvalCounts, OutputMetrics, QueryResult};

    fn metrics(n: u32, node: Option<f64>, doc: Option<f64>) -> Metrics {
        Metrics {
            queries: n,
            node_r10: node,
            doc_r10: doc,
            node_mrr: node,
            doc_mrr: doc,
            output: None,
        }
    }

    fn report() -> EvalReport {
        EvalReport {
            v: REPORT_VERSION,
            engine: EvalEngine::Sqlite,
            queries_sha256: "q".into(),
            corpus_sha256: None,
            index_version: "i1".into(),
            as_of_ms: 1_782_864_000_000,
            counts: EvalCounts {
                nodes: 5,
                documents: 4,
                queries: 3,
            },
            overall: metrics(3, Some(0.5), Some(1.0)),
            by_category: BTreeMap::from([
                (EvalCategory::Spanish, metrics(2, Some(0.25), None)),
                (EvalCategory::Document, metrics(1, None, Some(1.0))),
            ]),
            by_lang: BTreeMap::from([("es".to_owned(), metrics(3, Some(0.5), Some(1.0)))]),
            queries: vec![
                QueryResult {
                    id: "s1".into(),
                    category: EvalCategory::Spanish,
                    lang: "es".into(),
                    node_ranks: vec![Some(1), None],
                    doc_ranks: vec![],
                    output: None,
                },
                QueryResult {
                    id: "s2".into(),
                    category: EvalCategory::Spanish,
                    lang: "es".into(),
                    node_ranks: vec![Some(11)],
                    doc_ranks: vec![],
                    output: None,
                },
                QueryResult {
                    id: "d1".into(),
                    category: EvalCategory::Document,
                    lang: "es".into(),
                    node_ranks: vec![],
                    doc_ranks: vec![Some(10)],
                    output: None,
                },
            ],
        }
    }

    fn regression(group: &str, metric: &str, baseline: f64, current: f64) -> Regression {
        Regression {
            group: group.into(),
            metric: metric.into(),
            baseline,
            current,
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_tempdir_is_0700_and_removed_on_drop() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_tempdir().unwrap();
        let path = dir.path().to_path_buf();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn private_tempdir_with_uses_the_prefix() {
        let dir = private_tempdir_with("hippocampus-profile-").unwrap();
        let name = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with("hippocampus-profile-"));
    }

    #[test]
    fn default_baseline_sits_beside_the_queries() {
        assert_eq!(
            default_baseline(Path::new("a/q.yaml")),
            Path::new("a/q.baseline.json")
        );
        assert_eq!(
            default_baseline(Path::new("q.yaml")),
            Path::new("q.baseline.json")
        );
    }

    #[test]
    fn inside_repository_checks_every_ancestor() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        assert!(!inside_repository(&nested.join("q.yaml")));
        std::fs::create_dir(root.path().join(".git")).unwrap();
        assert!(inside_repository(&nested.join("q.yaml")));
        assert!(inside_repository(&nested.join("q.baseline.json")));
        std::fs::write(nested.join("q.yaml"), b"").unwrap();
        assert!(inside_repository(&nested.join("q.yaml")));
    }

    #[test]
    fn recorded_text_marks_missing_metrics_and_lists_misses() {
        let text = report_text(
            &report(),
            &[],
            Status::Recorded(Path::new("/x/q.baseline.json")),
        );
        let expected = "\
eval · sqlite · 3 queries · 5 nodes · 4 documents · semantic on · as_of 2026-07-01
group           n  node R@10   doc R@10  node MRR   doc MRR   visible    detail  median     max
overall         3      0.500      1.000     0.500     1.000         -         -       -       -
spanish         2      0.250          -     0.250         -         -         -       -       -
document        1          -      1.000         -     1.000         -         -       -       -
lang es         3      0.500      1.000     0.500     1.000         -         -       -       -
missed@10: s1, s2
baseline recorded: /x/q.baseline.json
";
        assert_eq!(text, expected);
    }

    #[test]
    fn table_shows_output_counts_and_lengths() {
        let mut report = report();
        report.overall.output = Some(OutputMetrics {
            targets: 72,
            visible: 38,
            detail: 30,
            median_chars: 39_812,
            max_chars: 40_000,
        });
        let text = report_text(&report, &[], Status::NoBaseline);
        assert!(text.contains(
            "overall         3      0.500      1.000     0.500     1.000     38/72     30/72   39812   40000\n"
        ));
    }

    #[test]
    fn compared_text_without_regressions() {
        let status = Status::Compared {
            path: Path::new("b.json"),
            index_changed: false,
        };
        let text = report_text(&report(), &[], status);
        assert!(text.ends_with("baseline: compared b.json · 0 regressions\n"));
        assert!(!text.contains("note:"));
    }

    #[test]
    fn compared_text_with_regressions_and_index_note() {
        let status = Status::Compared {
            path: Path::new("b.json"),
            index_changed: true,
        };
        let regs = [
            regression("spanish", "node MRR", 0.854, 0.812),
            regression("overall", "doc R@10", 1.0, 0.9),
        ];
        let text = report_text(&report(), &regs, status);
        assert!(text.contains("regressed: spanish node MRR 0.854 -> 0.812 (-0.042)\n"));
        assert!(text.contains("regressed: overall doc R@10 1.000 -> 0.900 (-0.100)\n"));
        assert!(text.contains(
            "note: index version changed since the baseline\nbaseline: compared b.json · 2 regressions\n"
        ));
    }
}
