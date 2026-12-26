//! Copies between real databases: PostgreSQL <-> MySQL and SQLite -> PostgreSQL.
//!
//! Needs `ROWLENS_TEST_PG_URL` / `ROWLENS_TEST_MYSQL_URL`; without them the
//! tests print a notice and pass.

use std::sync::Arc;

use async_trait::async_trait;
use futures::StreamExt;
use rowlens_core::{
    Column, Connection, ConnectionConfig, DriverKind, QueryEvent, Result, Row, Value,
};
use rowlens_transfer::{
    DriverSink, DriverSource, ImportMode, RowSource, TransferOptions, run_transfer,
};

const ROWS: i64 = 1203;

async fn connect_env(var: &str) -> Option<Arc<dyn Connection>> {
    let Ok(url) = std::env::var(var) else {
        eprintln!("{var} not set; skipping integration test");
        return None;
    };
    Some(connect(&ConnectionConfig::from_url(&url).unwrap()).await)
}

async fn connect(config: &ConnectionConfig) -> Arc<dyn Connection> {
    rowlens_drivers::driver_for(config.kind)
        .unwrap()
        .connect(config)
        .await
        .unwrap()
}

async fn sqlite(path: &std::path::Path) -> Arc<dyn Connection> {
    let mut c = ConnectionConfig::new(DriverKind::Sqlite);
    c.database = Some(path.to_string_lossy().into_owned());
    connect(&c).await
}

async fn exec(conn: &dyn Connection, sql: &str) -> Vec<Row> {
    let mut stream = conn.execute(sql, 1000).await.unwrap();
    let mut rows = Vec::new();
    while let Some(event) = stream.next().await {
        if let QueryEvent::Rows(r) = event.unwrap() {
            rows.extend(r);
        }
    }
    rows
}

fn create_sql(kind: DriverKind, table: &str) -> String {
    let (dec, boolean, blob, ts) = match kind {
        DriverKind::Postgres => ("NUMERIC(10,2)", "BOOLEAN", "BYTEA", "TIMESTAMP"),
        DriverKind::MySql => ("DECIMAL(10,2)", "BOOLEAN", "BLOB", "DATETIME"),
        DriverKind::Sqlite => ("NUMERIC", "BOOLEAN", "BLOB", "TEXT"),
        DriverKind::SqlServer => ("DECIMAL(10,2)", "BIT", "VARBINARY(MAX)", "DATETIME2"),
        DriverKind::MongoDb | DriverKind::Redis => unreachable!("not a SQL database"),
    };
    format!(
        "CREATE TABLE {table} (id INTEGER PRIMARY KEY, name VARCHAR(50), amount {dec}, \
         flag {boolean}, data {blob}, created {ts}, note TEXT)"
    )
}

async fn recreate(conn: &dyn Connection, table: &str) {
    exec(conn, &format!("DROP TABLE IF EXISTS {table}")).await;
    exec(conn, &create_sql(conn.kind(), table)).await;
}

fn sample_rows() -> Vec<Row> {
    let mut rows = vec![
        vec![
            Value::Int(1),
            Value::Text("O'Brien \"q\" \\ é".into()),
            Value::Decimal("12.50".into()),
            Value::Bool(true),
            Value::Bytes(vec![0, 0xff, 0x5c, 0x27]),
            Value::Text("2024-02-29 12:34:56".into()),
            Value::Text("it's; DROP TABLE x; --".into()),
        ],
        vec![
            Value::Int(2),
            Value::Null,
            Value::Null,
            Value::Bool(false),
            Value::Null,
            Value::Null,
            Value::Text(String::new()),
        ],
    ];
    for i in 3..=ROWS {
        rows.push(vec![
            Value::Int(i),
            Value::Text(format!("name {i}")),
            Value::Decimal(format!("{}.{:02}", i, i % 100)),
            Value::Bool(i % 2 == 0),
            Value::Bytes(vec![(i % 256) as u8; 40]),
            Value::Text(format!("2024-01-{:02} 10:00:00", 1 + i % 28)),
            Value::Null,
        ]);
    }
    rows
}

struct VecSource(Vec<Row>, usize, Option<usize>);

#[async_trait]
impl RowSource for VecSource {
    async fn columns(&mut self) -> Result<Vec<Column>> {
        Ok(["id", "name", "amount", "flag", "data", "created", "note"]
            .iter()
            .map(|n| Column {
                name: n.to_string(),
                type_name: String::new(),
            })
            .collect())
    }

    async fn next_batch(&mut self, max: usize) -> Result<Vec<Row>> {
        // Optionally fail once `fail_after` rows were produced.
        if self.2.is_some_and(|n| self.1 >= n) {
            return Err(rowlens_core::Error::Query(rowlens_core::QueryError::new(
                "source failed",
            )));
        }
        let end = (self.1 + max).min(self.0.len());
        let batch = self.0[self.1..end].to_vec();
        self.1 = end;
        Ok(batch)
    }
}

/// Seed `table` through a DriverSink (itself under test).
async fn seed(conn: &Arc<dyn Connection>, table: &str) {
    recreate(&**conn, table).await;
    let stats = run_transfer(
        &mut VecSource(sample_rows(), 0, None),
        &mut DriverSink::new(conn.clone(), None, table),
        &TransferOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(stats.rows_verified, Some(ROWS as u64));
}

/// Values compared across databases (booleans as 0/1, numbers by value).
fn normalize(v: &Value) -> String {
    match v {
        Value::Null => "NULL".into(),
        Value::Bool(b) => i64::from(*b).to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Decimal(s) => s.parse::<f64>().map(|f| f.to_string()).unwrap_or(s.clone()),
        Value::Bytes(b) => b.iter().map(|x| format!("{x:02x}")).collect(),
        Value::Text(s) | Value::Json(s) => s.clone(),
        Value::Unsupported(t) => format!("<{t}>"),
    }
}

async fn table_rows(conn: &dyn Connection, table: &str) -> Vec<Vec<String>> {
    exec(
        conn,
        &format!("SELECT id, name, amount, flag, data, created, note FROM {table} ORDER BY id"),
    )
    .await
    .iter()
    .map(|r| r.iter().map(normalize).collect())
    .collect()
}

async fn count(conn: &dyn Connection, table: &str) -> i64 {
    match exec(conn, &format!("SELECT COUNT(*) FROM {table}")).await[0][0] {
        Value::Int(n) => n,
        ref other => panic!("{other:?}"),
    }
}

/// Copy `src_table` of `src` into a fresh `dst_table` of `dst` and compare.
async fn copy_and_compare(
    src: &Arc<dyn Connection>,
    src_table: &str,
    dst: &Arc<dyn Connection>,
    dst_table: &str,
) {
    recreate(&**dst, dst_table).await;
    let options = TransferOptions {
        batch_size: 250,
        ..TransferOptions::default()
    };
    let stats = run_transfer(
        &mut DriverSource::table(src.clone(), None, src_table).with_fetch_size(100),
        &mut DriverSink::new(dst.clone(), None, dst_table).with_rows_per_statement(64),
        &options,
    )
    .await
    .unwrap();
    assert_eq!(stats.rows_read, ROWS as u64);
    assert_eq!(stats.rows_written, ROWS as u64);
    assert_eq!(stats.rows_verified, Some(ROWS as u64));
    assert!(stats.is_complete());
    let expected = table_rows(&**src, src_table).await;
    let got = table_rows(&**dst, dst_table).await;
    assert_eq!(got.len(), expected.len());
    for (g, e) in got.iter().zip(&expected) {
        assert_eq!(g, e);
    }
}

#[tokio::test]
async fn postgres_to_mysql_and_back() {
    let (Some(pg), Some(my)) = (
        connect_env("ROWLENS_TEST_PG_URL").await,
        connect_env("ROWLENS_TEST_MYSQL_URL").await,
    ) else {
        return;
    };
    seed(&pg, "tdrv_xfer_pg_src").await;
    copy_and_compare(&pg, "tdrv_xfer_pg_src", &my, "tdrv_xfer_my_dst").await;
    // MySQL -> PostgreSQL, from the table just filled.
    copy_and_compare(&my, "tdrv_xfer_my_dst", &pg, "tdrv_xfer_pg_dst").await;

    exec(&*pg, "DROP TABLE tdrv_xfer_pg_src").await;
    exec(&*pg, "DROP TABLE tdrv_xfer_pg_dst").await;
    exec(&*my, "DROP TABLE tdrv_xfer_my_dst").await;
}

#[tokio::test]
async fn sqlite_to_postgres() {
    let Some(pg) = connect_env("ROWLENS_TEST_PG_URL").await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let lite = sqlite(&dir.path().join("src.db")).await;
    seed(&lite, "src").await;
    copy_and_compare(&lite, "src", &pg, "tdrv_xfer_from_sqlite").await;
    exec(&*pg, "DROP TABLE tdrv_xfer_from_sqlite").await;
}

/// Failures roll back (duplicate keys, a source error after a truncate) and
/// `TruncateFirst` replaces the rows.
#[tokio::test]
async fn failures_roll_back_and_truncate_first_replaces() {
    let (Some(pg), Some(my)) = (
        connect_env("ROWLENS_TEST_PG_URL").await,
        connect_env("ROWLENS_TEST_MYSQL_URL").await,
    ) else {
        return;
    };
    for dst in [&pg, &my] {
        let table = if dst.kind() == DriverKind::Postgres {
            "tdrv_xfer_modes_pg"
        } else {
            "tdrv_xfer_modes_my"
        };
        seed(dst, table).await;
        let options = TransferOptions {
            batch_size: 100,
            ..TransferOptions::default()
        };

        // Appending the same keys again fails and changes nothing.
        let err = run_transfer(
            &mut VecSource(sample_rows(), 0, None),
            &mut DriverSink::new(dst.clone(), None, table),
            &options,
        )
        .await
        .unwrap_err();
        assert!(!err.to_string().is_empty());
        assert_eq!(count(&**dst, table).await, ROWS);

        // TruncateFirst whose source dies midway: the delete is undone too.
        let truncate = TransferOptions {
            mode: ImportMode::TruncateFirst,
            ..options
        };
        let fewer: Vec<Row> = sample_rows().into_iter().take(500).collect();
        assert!(
            run_transfer(
                &mut VecSource(fewer.clone(), 0, Some(200)),
                &mut DriverSink::new(dst.clone(), None, table),
                &truncate,
            )
            .await
            .is_err()
        );
        assert_eq!(count(&**dst, table).await, ROWS);

        // TruncateFirst that succeeds: exactly the new rows.
        let stats = run_transfer(
            &mut VecSource(fewer, 0, None),
            &mut DriverSink::new(dst.clone(), None, table),
            &truncate,
        )
        .await
        .unwrap();
        assert_eq!(stats.rows_verified, Some(500));
        assert_eq!(count(&**dst, table).await, 500);
        // The connection is usable (no transaction left open).
        exec(&**dst, &format!("DROP TABLE {table}")).await;
    }
}

/// A query source with bind parameters, streamed in small batches.
#[tokio::test]
async fn query_source_with_params() {
    let Some(pg) = connect_env("ROWLENS_TEST_PG_URL").await else {
        return;
    };
    let mut src = DriverSource::query(
        pg.clone(),
        "SELECT g, $1::text || g FROM generate_series(1, $2::int) g",
        vec![Value::Text("n".into()), Value::Int(25)],
    )
    .with_fetch_size(4);
    let cols = src.columns().await.unwrap();
    assert_eq!(cols.len(), 2);
    let mut total = 0;
    loop {
        let batch = src.next_batch(7).await.unwrap();
        if batch.is_empty() {
            break;
        }
        assert!(batch.len() <= 7);
        total += batch.len();
        assert_eq!(
            batch[0][1],
            Value::Text(format!("n{}", total - batch.len() + 1))
        );
    }
    assert_eq!(total, 25);
}

#[tokio::test]
async fn postgres_fast_copy_dump_50k_rows() {
    let Some(pg) = connect_env("ROWLENS_TEST_PG_URL").await else {
        return;
    };
    let table = "rowlens_fast_dump_test";
    exec(&*pg, &format!("DROP TABLE IF EXISTS {table}")).await;
    exec(
        &*pg,
        &format!("CREATE TABLE {table} (id INT PRIMARY KEY, payload TEXT NOT NULL)"),
    )
    .await;
    exec(
        &*pg,
        &format!("INSERT INTO {table} SELECT g, 'payload-' || g FROM generate_series(1, 50000) g"),
    )
    .await;

    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("dump.csv.gz");
    let opts = rowlens_transfer::DumpOptions {
        format: rowlens_transfer::DumpFormat::FastCsv,
        gzip: true,
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let stats =
        rowlens_transfer::dump_table_fast(pg.clone(), None, table, &out_path, &opts, None, None)
            .await
            .unwrap();
    let elapsed = started.elapsed();

    assert!(stats.used_copy_out);
    assert!(stats.bytes_written > 500_000);

    // Verify the gzipped CSV has header + 50,000 rows.
    let file = std::fs::File::open(&out_path).unwrap();
    let mut decoder = flate2::read::GzDecoder::new(file);
    let mut text = String::new();
    std::io::Read::read_to_string(&mut decoder, &mut text).unwrap();
    assert_eq!(text.lines().count(), 50_001);
    eprintln!(
        "postgres_fast_copy_dump_50k_rows: {} raw bytes in {:?}",
        stats.bytes_written, elapsed
    );

    exec(&*pg, &format!("DROP TABLE {table}")).await;
}

/// Dump two FK-linked tables the way the Dump screen does (DDL from
/// introspection, parallel INSERT parts, merged into one gzip file), drop
/// them, restore the file, and check rows, the backslash value and that the
/// identity sequence was moved past the restored ids.
async fn dump_restore_roundtrip(
    conn: Arc<dyn Connection>,
    schema: &str,
    opener_url: Option<String>,
) {
    let kind = conn.kind();
    let dialect = match kind {
        DriverKind::Postgres => rowlens_sql::Dialect::Postgres,
        DriverKind::MySql => rowlens_sql::Dialect::MySql,
        DriverKind::Sqlite => rowlens_sql::Dialect::Sqlite,
        DriverKind::SqlServer => rowlens_sql::Dialect::SqlServer,
        DriverKind::MongoDb | DriverKind::Redis => unreachable!("not a SQL database"),
    };
    let auto = match kind {
        DriverKind::Postgres => "SERIAL PRIMARY KEY",
        DriverKind::MySql => "INT AUTO_INCREMENT PRIMARY KEY",
        DriverKind::Sqlite => "INTEGER PRIMARY KEY AUTOINCREMENT",
        DriverKind::SqlServer => "INT IDENTITY(1,1) PRIMARY KEY",
        DriverKind::MongoDb | DriverKind::Redis => unreachable!("not a SQL database"),
    };
    // Names sort child-first, so a naive dump order would break the FK.
    exec(&*conn, "DROP TABLE IF EXISTS rl_a_child").await;
    exec(&*conn, "DROP TABLE IF EXISTS rl_b_parent").await;
    exec(
        &*conn,
        &format!("CREATE TABLE rl_b_parent (id {auto}, path VARCHAR(100))"),
    )
    .await;
    exec(
        &*conn,
        "CREATE TABLE rl_a_child (id INT PRIMARY KEY, parent_id INT REFERENCES rl_b_parent(id))",
    )
    .await;
    let backslash = if kind == DriverKind::MySql {
        r"'C:\\dir\\'"
    } else {
        r"'C:\dir\'"
    };
    exec(
        &*conn,
        &format!("INSERT INTO rl_b_parent (path) VALUES ({backslash}), ('it''s; ok')"),
    )
    .await;
    exec(&*conn, "INSERT INTO rl_a_child VALUES (1, 1), (2, 2)").await;

    let catalog = rowlens_introspect::introspect_schema(&*conn, schema)
        .await
        .unwrap();
    let tables = vec!["rl_a_child".to_string(), "rl_b_parent".to_string()];
    let picked: Vec<_> = catalog
        .tables
        .iter()
        .filter(|t| tables.contains(&t.name))
        .collect();
    assert_eq!(picked.len(), 2);
    let schema_opt = (!schema.is_empty()).then_some(schema);
    let (header, footer) = rowlens_meta::generate_dump_ddl(dialect, schema_opt, &picked, true);

    let dir = tempfile::tempdir().unwrap();
    let shared = conn.clone();
    let opener: rowlens_transfer::ConnectionOpener = Arc::new(move || {
        let url = opener_url.clone();
        let shared = shared.clone();
        Box::pin(async move {
            Ok(match url {
                Some(u) => connect(&ConnectionConfig::from_url(&u).unwrap()).await,
                None => shared,
            })
        })
    });
    let opts = rowlens_transfer::DumpOptions {
        format: rowlens_transfer::DumpFormat::SqlInsert,
        gzip: false,
        batch_size: 1000,
        jobs: 2,
    };
    let summary = rowlens_transfer::dump_schema_parallel(
        opener,
        schema_opt.map(str::to_owned),
        tables.clone(),
        dir.path(),
        opts,
        None,
        None,
    )
    .await
    .unwrap();
    assert!(summary.failed.is_empty(), "{:?}", summary.failed);
    let parts: Vec<_> = rowlens_meta::dependency_order(&picked)
        .iter()
        .map(|t| dir.path().join(format!("{}.sql", t.name)))
        .collect();
    let out = dir.path().join("dump.sql.gz");
    rowlens_transfer::merge_sql_files(&out, &header, &parts, &footer, true).unwrap();

    exec(&*conn, "DROP TABLE rl_a_child").await;
    exec(&*conn, "DROP TABLE rl_b_parent").await;

    let stats = rowlens_transfer::restore_sql_file(
        conn.clone(),
        &out,
        &rowlens_transfer::RestoreOptions::default(),
        None,
        None,
    )
    .await
    .unwrap();
    assert!(
        stats.failed_statements.is_empty(),
        "{:?}",
        stats.failed_statements
    );

    let rows = exec(&*conn, "SELECT path FROM rl_b_parent ORDER BY id").await;
    assert_eq!(rows[0][0], Value::Text(r"C:\dir\".into()), "{kind:?}");
    assert_eq!(rows[1][0], Value::Text("it's; ok".into()));
    assert_eq!(exec(&*conn, "SELECT id FROM rl_a_child").await.len(), 2);
    // The next generated id must not collide with the restored ones.
    exec(&*conn, "INSERT INTO rl_b_parent (path) VALUES ('new')").await;
    let max = exec(&*conn, "SELECT MAX(id) FROM rl_b_parent").await;
    assert!(
        matches!(max[0][0], Value::Int(3)),
        "{kind:?}: {:?}",
        max[0][0]
    );

    exec(&*conn, "DROP TABLE rl_a_child").await;
    exec(&*conn, "DROP TABLE rl_b_parent").await;
}

#[tokio::test]
async fn sqlite_dump_restore_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let conn = sqlite(&dir.path().join("rt.sqlite")).await;
    dump_restore_roundtrip(conn, "main", None).await;
}

#[tokio::test]
async fn postgres_dump_restore_roundtrip() {
    let Some(pg) = connect_env("ROWLENS_TEST_PG_URL").await else {
        return;
    };
    dump_restore_roundtrip(pg, "public", std::env::var("ROWLENS_TEST_PG_URL").ok()).await;
}

#[tokio::test]
async fn mysql_dump_restore_roundtrip() {
    let Some(my) = connect_env("ROWLENS_TEST_MYSQL_URL").await else {
        return;
    };
    let db = exec(&*my, "SELECT DATABASE()").await;
    let Value::Text(db) = db[0][0].clone() else {
        panic!("no current database");
    };
    dump_restore_roundtrip(my, &db, std::env::var("ROWLENS_TEST_MYSQL_URL").ok()).await;
}

/// "Continue on error" inside a transaction keeps the good statements on
/// PostgreSQL, where one failure would otherwise abort the transaction.
#[tokio::test]
async fn postgres_restore_continue_on_error_in_transaction() {
    let Some(pg) = connect_env("ROWLENS_TEST_PG_URL").await else {
        return;
    };
    exec(&*pg, "DROP TABLE IF EXISTS rl_restore_cont").await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.sql");
    std::fs::write(
        &file,
        "CREATE TABLE rl_restore_cont (id INT PRIMARY KEY);\n\
         INSERT INTO rl_restore_cont VALUES (1);\n\
         INSERT INTO no_such_table VALUES (1);\n\
         INSERT INTO rl_restore_cont VALUES (2);\n",
    )
    .unwrap();
    let stats = rowlens_transfer::restore_sql_file(
        pg.clone(),
        &file,
        &rowlens_transfer::RestoreOptions {
            transactional: true,
            stop_on_error: false,
        },
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(stats.statements_executed, 3);
    assert_eq!(stats.failed_statements.len(), 1);
    assert_eq!(exec(&*pg, "SELECT id FROM rl_restore_cont").await.len(), 2);
    exec(&*pg, "DROP TABLE rl_restore_cont").await;
}

/// A cancelled dump reports `Cancelled` and leaves no per-table file behind.
#[tokio::test]
async fn cancelled_dump_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let conn = sqlite(&dir.path().join("c.sqlite")).await;
    exec(&*conn, "CREATE TABLE big (id INTEGER PRIMARY KEY)").await;
    exec(
        &*conn,
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000) \
         INSERT INTO big SELECT i FROM n",
    )
    .await;
    let out = dir.path().join("parts");
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let shared = conn.clone();
    let opener: rowlens_transfer::ConnectionOpener = Arc::new(move || {
        let c = shared.clone();
        Box::pin(async move { Ok(c) })
    });
    let result = rowlens_transfer::dump_schema_parallel(
        opener,
        None,
        vec!["big".into()],
        &out,
        rowlens_transfer::DumpOptions {
            format: rowlens_transfer::DumpFormat::SqlInsert,
            gzip: false,
            batch_size: 100,
            jobs: 1,
        },
        None,
        Some(cancel),
    )
    .await;
    assert!(
        matches!(result, Err(rowlens_core::Error::Cancelled)),
        "{result:?}"
    );
    assert!(!out.join("big.sql").exists());
}

#[tokio::test]
async fn sqlserver_dump_restore_roundtrip() {
    let Some(ms) = connect_env("ROWLENS_TEST_MSSQL_URL").await else {
        return;
    };
    dump_restore_roundtrip(ms, "dbo", std::env::var("ROWLENS_TEST_MSSQL_URL").ok()).await;
}

async fn restore(
    conn: &Arc<dyn Connection>,
    script: &str,
    stop_on_error: bool,
) -> rowlens_core::Result<rowlens_transfer::RestoreStats> {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.sql");
    std::fs::write(&file, script).unwrap();
    rowlens_transfer::restore_sql_file(
        conn.clone(),
        &file,
        &rowlens_transfer::RestoreOptions {
            transactional: true,
            stop_on_error,
        },
        None,
        None,
    )
    .await
}

/// GO batches, and savepoints for "continue on error".
#[tokio::test]
async fn sqlserver_restores_go_batches() {
    let Some(ms) = connect_env("ROWLENS_TEST_MSSQL_URL").await else {
        return;
    };
    exec(&*ms, "DROP PROCEDURE IF EXISTS rl_go_p").await;
    exec(&*ms, "DROP TABLE IF EXISTS rl_go_t").await;
    let script = "CREATE TABLE rl_go_t (id int PRIMARY KEY);\nGO\n\
         INSERT INTO rl_go_t VALUES (1);\n\
         INSERT INTO rl_go_t VALUES (1);\n\
         DECLARE @x int = 2;\nINSERT INTO rl_go_t VALUES (@x);\nGO\n\
         CREATE PROCEDURE rl_go_p AS\nBEGIN\nSELECT 1; SELECT 2;\nEND\nGO\n";
    let stats = restore(&ms, script, false).await.unwrap();
    assert_eq!(stats.failed_statements.len(), 1, "{stats:?}");
    assert_eq!(exec(&*ms, "SELECT id FROM rl_go_t").await.len(), 2);
    exec(&*ms, "EXEC rl_go_p").await;

    // This error ends the transaction in the server: said, not hidden.
    let err = restore(
        &ms,
        "INSERT INTO rl_go_t VALUES (7);\nINSERT INTO rl_go_t VALUES ('abc');\n\
         INSERT INTO rl_go_t VALUES (8);\n",
        false,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("statement 2"), "{err}");
    assert_eq!(exec(&*ms, "SELECT id FROM rl_go_t").await.len(), 2);
    exec(&*ms, "DROP PROCEDURE rl_go_p").await;
    exec(&*ms, "DROP TABLE rl_go_t").await;
}

/// What pg_dump writes: COPY data becomes the same rows.
#[tokio::test]
async fn postgres_restores_copy_data() {
    let Some(pg) = connect_env("ROWLENS_TEST_PG_URL").await else {
        return;
    };
    exec(&*pg, "DROP TABLE IF EXISTS public.rl_copy_t").await;
    let script = "\\restrict x\n\
         CREATE TABLE public.rl_copy_t (id int GENERATED ALWAYS AS IDENTITY, a text, b bytea, \
         c int[], d jsonb, e timestamptz);\n\
         COPY public.rl_copy_t (id, a, b, c, d, e) FROM stdin;\n\
         5\tit's; a\\\\b\\nc\t\\\\x00ff\t{1,2}\t{\"k\": \"v\"}\t2024-01-01 00:00:00+00\n\
         6\t\\N\t\\N\t\\N\t\\N\t\\N\n\
         \\.\n\
         CREATE FUNCTION public.rl_copy_f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; END;\n\
         DROP FUNCTION public.rl_copy_f();\n\\unrestrict x\n";
    restore(&pg, script, true).await.unwrap();
    let rows = exec(
        &*pg,
        "SELECT id, a, b, c[2], d->>'k' FROM public.rl_copy_t ORDER BY id",
    )
    .await;
    assert_eq!(
        rows[0],
        [
            Value::Int(5),
            Value::Text("it's; a\\b\nc".into()),
            Value::Bytes(vec![0, 255]),
            Value::Int(2),
            Value::Text("v".into()),
        ]
    );
    assert_eq!((&rows[1][0], &rows[1][1]), (&Value::Int(6), &Value::Null));
    exec(&*pg, "DROP TABLE public.rl_copy_t").await;
}

/// What mysqldump writes: DELIMITER lines and versioned comments.
#[tokio::test]
async fn mysql_restores_delimiter_scripts() {
    let Some(my) = connect_env("ROWLENS_TEST_MYSQL_URL").await else {
        return;
    };
    exec(&*my, "DROP TABLE IF EXISTS rl_delim_t").await;
    let script = "/*!40014 SET @OLD_FK=@@FOREIGN_KEY_CHECKS, FOREIGN_KEY_CHECKS=0 */;\n\
         CREATE TABLE `rl_delim_t` (`id` int PRIMARY KEY, `n` int) COMMENT='a;b';\n\
         # a comment; isn't a statement\n\
         DELIMITER ;;\n\
         CREATE TRIGGER rl_delim_trg BEFORE INSERT ON rl_delim_t FOR EACH ROW BEGIN\n\
         SET NEW.n = 1; SET NEW.n = NEW.n + 1;\nEND ;;\nDELIMITER ;\n\
         INSERT INTO `rl_delim_t` (`id`) VALUES (1);\n\
         /*!40014 SET FOREIGN_KEY_CHECKS=@OLD_FK */;\n";
    let stats = restore(&my, script, true).await;
    // The server may not let this user create triggers with binary logging on.
    match stats {
        Ok(stats) => {
            assert_eq!(stats.statements_executed, 5);
            assert_eq!(
                exec(&*my, "SELECT n FROM rl_delim_t").await,
                [[Value::Int(2)]]
            );
        }
        Err(e) => assert!(e.to_string().contains("log_bin_trust"), "{e}"),
    }
    exec(&*my, "DROP TABLE IF EXISTS rl_delim_t").await;
}
