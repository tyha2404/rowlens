//! SQL Server integration tests (TDS driver on `tiberius`).
//!
//! Start a server (`scripts/test-db.sh mssql`, or any SQL Server / Azure SQL
//! Edge container) and set `ROWLENS_TEST_MSSQL_URL`, e.g.
//! `sqlserver://sa:Rowlens_Pass1@127.0.0.1:14333/master?sslmode=require`.
//! Without it the tests print a notice and pass.

mod common;

use std::time::{Duration, Instant};

use common::*;
use rowlens_core::{Column, Connection, DriverKind, Error, QueryEvent, Row, TableKind, Value};
use rowlens_sql::{
    ColumnFilterSpec, Dialect, FilterOp, SortDirection, SortSpec, build_table_query,
    rewrite_query_keyset,
};

const VAR: &str = "ROWLENS_TEST_MSSQL_URL";

async fn drop_table(conn: &dyn Connection, name: &str) {
    run(conn, &format!("DROP TABLE IF EXISTS {name}"), 10)
        .await
        .unwrap();
}

/// One test at a time: they create tables and read the system catalog, and
/// SQL Server ends one of two sessions that do so at once as a deadlock victim
/// (error 1205).
async fn turn() -> tokio::sync::MutexGuard<'static, ()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    TURN.lock().await
}

#[tokio::test]
async fn connects_and_reports_its_version() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    conn.ping().await.unwrap();
    let version = conn.server_version().await.unwrap();
    assert!(
        version.starts_with("SQL Server") || version.starts_with("Azure SQL"),
        "{version}"
    );
    assert!(conn.current_database().await.unwrap().is_some());
    assert_eq!(conn.current_schema().await.unwrap().as_deref(), Some("dbo"));
    let dbs = conn.list_databases().await.unwrap();
    assert!(dbs.iter().any(|d| d == "master"), "{dbs:?}");
    assert_eq!(conn.begin_statement(), "BEGIN TRANSACTION");
    assert_eq!(conn.quote_ident("a]b"), "[a]]b]");
}

#[tokio::test]
async fn a_wrong_password_is_a_connection_error() {
    let _turn = turn().await;
    let Ok(url) = std::env::var(VAR) else {
        eprintln!("{VAR} not set; skipping integration test");
        return;
    };
    let mut config = rowlens_core::ConnectionConfig::from_url(&url).unwrap();
    config.password = Some("definitely-not-the-password".into());
    match common::connect(&config).await {
        Err(Error::Connect(message)) => assert!(!message.is_empty()),
        Err(other) => panic!("expected a connection error, got {other:?}"),
        Ok(_) => panic!("login with a wrong password succeeded"),
    }
}

#[tokio::test]
async fn ddl_dml_listing_foreign_keys_and_transactions() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let conn = &*conn;
    drop_table(conn, "dbo.rl_ms_child").await;
    drop_table(conn, "dbo.rl_ms_parent").await;
    run(
        conn,
        "CREATE TABLE dbo.rl_ms_parent (id INT PRIMARY KEY, name NVARCHAR(40) NOT NULL)",
        10,
    )
    .await
    .unwrap();
    run(
        conn,
        "CREATE TABLE dbo.rl_ms_child (id INT IDENTITY(1,1) PRIMARY KEY, parent_id INT NULL, \
         CONSTRAINT fk_ms_child_parent FOREIGN KEY (parent_id) REFERENCES dbo.rl_ms_parent (id))",
        10,
    )
    .await
    .unwrap();

    let ddl = run(
        conn,
        "CREATE VIEW dbo.rl_ms_view AS SELECT id FROM dbo.rl_ms_parent",
        10,
    )
    .await;
    // A leftover view from an earlier run is fine; anything else is not.
    if let Err(e) = ddl {
        assert!(e.to_string().contains("already"), "{e}");
    }

    let inserted = run(
        conn,
        "INSERT INTO dbo.rl_ms_parent VALUES (1, N'a'), (2, N'b')",
        10,
    )
    .await
    .unwrap();
    assert_eq!(rows_affected(&inserted), Some(2));
    let updated = run(conn, "UPDATE dbo.rl_ms_parent SET name = N'z'", 10)
        .await
        .unwrap();
    assert_eq!(rows_affected(&updated), Some(2));
    let selected = run(
        conn,
        "SELECT id, name FROM dbo.rl_ms_parent ORDER BY id",
        10,
    )
    .await
    .unwrap();
    assert!(matches!(selected.first(), Some(QueryEvent::Columns(c)) if c.len() == 2));
    let got = rows(&selected);
    assert_eq!(got.len(), 2);
    assert_eq!(got[1][1], Value::Text("z".into()));
    run(
        conn,
        "INSERT INTO dbo.rl_ms_child (parent_id) VALUES (1)",
        10,
    )
    .await
    .unwrap();

    let schemas = conn.list_schemas().await.unwrap();
    assert!(schemas.iter().any(|s| s == "dbo"), "{schemas:?}");
    let tables = conn.list_tables("dbo").await.unwrap();
    let find = |name: &str| tables.iter().find(|t| t.name == name);
    assert_eq!(find("rl_ms_parent").map(|t| t.kind), Some(TableKind::Table));
    assert_eq!(find("rl_ms_view").map(|t| t.kind), Some(TableKind::View));

    let columns = conn.list_columns("dbo").await.unwrap();
    let col = |table: &str, name: &str| {
        columns
            .iter()
            .find(|c| c.table == table && c.name == name)
            .unwrap_or_else(|| panic!("{table}.{name} missing"))
    };
    assert!(col("rl_ms_child", "id").primary_key);
    assert!(!col("rl_ms_child", "id").nullable);
    assert!(col("rl_ms_child", "parent_id").nullable);
    assert_eq!(col("rl_ms_parent", "name").type_name, "nvarchar(40)");
    let fk = col("rl_ms_child", "parent_id")
        .foreign_key
        .as_ref()
        .expect("fk attached");
    assert_eq!(
        (fk.target_table.as_str(), fk.target_column.as_str()),
        ("rl_ms_parent", "id")
    );
    let fks = conn.list_foreign_keys("dbo").await.unwrap();
    assert!(
        fks.iter().any(|f| f.constraint_name == "fk_ms_child_parent"
            && f.source_table == "rl_ms_child"
            && f.target_table == "rl_ms_parent"),
        "{fks:?}"
    );

    // A rolled-back transaction leaves nothing behind.
    run(conn, conn.begin_statement(), 10).await.unwrap();
    run(conn, "INSERT INTO dbo.rl_ms_parent VALUES (3, N'c')", 10)
        .await
        .unwrap();
    run(conn, "ROLLBACK", 10).await.unwrap();
    let count = run(conn, "SELECT count(*) FROM dbo.rl_ms_parent", 10)
        .await
        .unwrap();
    assert_eq!(rows(&count)[0][0].to_string(), "2");

    // Errors carry the server's number and message.
    match run(conn, "SELEC nope", 10).await {
        Err(Error::Query(e)) => {
            assert!(e.code.is_some(), "{e:?}");
            assert!(!e.message.is_empty());
        }
        other => panic!("expected a query error, got {other:?}"),
    }
    // ... and the session is still usable afterwards.
    conn.ping().await.unwrap();

    run(conn, "DROP VIEW IF EXISTS dbo.rl_ms_view", 10)
        .await
        .unwrap();
    drop_table(conn, "dbo.rl_ms_child").await;
    drop_table(conn, "dbo.rl_ms_parent").await;
}

#[tokio::test]
async fn values_of_every_common_type_are_decoded() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let conn = &*conn;
    drop_table(conn, "dbo.rl_ms_types").await;
    run(
        conn,
        "CREATE TABLE dbo.rl_ms_types (t tinyint, s smallint, i int, b bigint, d decimal(18,3), \
         f float, r real, bt bit, n nvarchar(50), v varchar(20), dt2 datetime2(3), dt datetime, \
         dte date, tm time(2), dto datetimeoffset(0), g uniqueidentifier, bin varbinary(8), \
         x xml, m money, nul int)",
        10,
    )
    .await
    .unwrap();
    run(
        conn,
        "INSERT INTO dbo.rl_ms_types VALUES (255, -3, 7, 9007199254740993, -12.340, 1.5, 1.1, 1, \
         N'héllo', 'abc', '2024-02-29 13:05:09.250', '2024-02-29 13:05:09', '2024-02-29', \
         '13:05:09.25', '2024-02-29 13:05:09 +07:00', '6F9619FF-8B86-D011-B42D-00C04FC964FF', \
         0xDEADBEEF, '<a>1</a>', 12.5, NULL)",
        10,
    )
    .await
    .unwrap();
    let events = run(conn, "SELECT * FROM dbo.rl_ms_types", 10)
        .await
        .unwrap();
    let columns = match &events[0] {
        QueryEvent::Columns(c) => c.clone(),
        other => panic!("{other:?}"),
    };
    let row = rows(&events).remove(0);
    let get = |name: &str| {
        let ix = columns.iter().position(|c| c.name == name).unwrap();
        row[ix].clone()
    };
    assert_eq!(get("t"), Value::Int(255));
    assert_eq!(get("s"), Value::Int(-3));
    assert_eq!(get("b"), Value::Int(9_007_199_254_740_993));
    assert_eq!(get("d"), Value::Decimal("-12.340".into()));
    assert_eq!(get("f"), Value::Float(1.5));
    assert_eq!(get("r"), Value::Float(1.1));
    assert_eq!(get("bt"), Value::Bool(true));
    assert_eq!(get("n"), Value::Text("héllo".into()));
    assert_eq!(get("v"), Value::Text("abc".into()));
    assert_eq!(get("dt2"), Value::Text("2024-02-29 13:05:09.25".into()));
    assert_eq!(get("dt"), Value::Text("2024-02-29 13:05:09".into()));
    assert_eq!(get("dte"), Value::Text("2024-02-29".into()));
    assert_eq!(get("tm"), Value::Text("13:05:09.25".into()));
    assert_eq!(get("dto"), Value::Text("2024-02-29 13:05:09 +07:00".into()));
    assert_eq!(
        get("g"),
        Value::Text("6f9619ff-8b86-d011-b42d-00c04fc964ff".into())
    );
    assert_eq!(get("bin"), Value::Bytes(vec![0xDE, 0xAD, 0xBE, 0xEF]));
    assert!(get("x").to_string().contains("<a>1</a>"), "{:?}", get("x"));
    assert_eq!(get("m").to_string(), "12.5");
    assert_eq!(get("nul"), Value::Null);
    let types: Vec<&str> = columns.iter().map(|c| c.type_name.as_str()).collect();
    assert!(
        types.contains(&"nvarchar") && types.contains(&"datetime2"),
        "{types:?}"
    );
    drop_table(conn, "dbo.rl_ms_types").await;
}

#[tokio::test]
async fn parameters_are_bound_not_spliced() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let conn = &*conn;
    drop_table(conn, "dbo.rl_ms_params").await;
    run(conn, "CREATE TABLE dbo.rl_ms_params (id INT, name NVARCHAR(40), score FLOAT, raw VARBINARY(8), ok BIT)", 10)
        .await
        .unwrap();
    let evil = "x'); DROP TABLE dbo.rl_ms_params; --";
    let mut stream = conn
        .execute_with_params(
            "INSERT INTO dbo.rl_ms_params VALUES (@P1, @P2, @P3, @P4, @P5)",
            &[
                Value::Int(5),
                Value::Text(evil.into()),
                Value::Float(2.5),
                Value::Bytes(vec![1, 2]),
                Value::Bool(true),
            ],
            10,
        )
        .await
        .unwrap();
    use futures::StreamExt;
    while let Some(event) = stream.next().await {
        event.unwrap();
    }
    let mut stream = conn
        .execute_with_params(
            "SELECT name, score, ok FROM dbo.rl_ms_params WHERE id = @P1 AND name = @P2",
            &[Value::Int(5), Value::Text(evil.into())],
            10,
        )
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.unwrap());
    }
    let got = rows(&events);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0][0], Value::Text(evil.into()));
    assert_eq!(got[0][1], Value::Float(2.5));
    assert_eq!(got[0][2], Value::Bool(true));
    // NULL binds too.
    let mut stream = conn
        .execute_with_params(
            "SELECT CASE WHEN @P1 IS NULL THEN 1 ELSE 0 END",
            &[Value::Null],
            10,
        )
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.unwrap());
    }
    assert_eq!(rows(&events)[0][0].to_string(), "1");
    drop_table(conn, "dbo.rl_ms_params").await;
}

#[tokio::test]
async fn results_stream_in_batches() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let events = run(
        &*conn,
        "SELECT TOP 1000 a.object_id FROM sys.all_objects a CROSS JOIN sys.all_objects b",
        100,
    )
    .await
    .unwrap();
    assert_eq!(rows(&events).len(), 1000);
    assert!(
        batch_sizes(&events).iter().all(|&n| n <= 100),
        "{:?}",
        batch_sizes(&events)
    );
    assert_eq!(rows_affected(&events), Some(1000));
}

#[tokio::test]
async fn cancel_stops_the_statement_and_keeps_the_session() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let handle = conn.cancel_handle();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(700)).await;
        handle.cancel().await.unwrap();
    });
    let started = Instant::now();
    let result = run(&*conn, "WAITFOR DELAY '00:00:30'", 10).await;
    canceller.await.unwrap();
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    // The same session keeps working, or the connection says it was retired
    // (Azure SQL Edge does that when the cancel lands before the first result)
    // and a new one does.
    let conn = if conn.is_closed() {
        connect_env(VAR).await.unwrap()
    } else {
        conn
    };
    let events = run(&*conn, "SELECT 42", 10).await.unwrap();
    assert_eq!(rows(&events)[0][0].to_string(), "42");
}

#[tokio::test]
async fn terminate_ends_the_session_from_another_connection() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let handle = conn.cancel_handle();
    let killer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(700)).await;
        handle.terminate().await.unwrap();
    });
    let started = Instant::now();
    let result = run(&*conn, "WAITFOR DELAY '00:00:30'", 10).await;
    killer.await.unwrap();
    assert!(result.is_err(), "the killed statement must fail");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn generated_paging_and_filter_queries_run_on_the_server() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let conn = &*conn;
    drop_table(conn, "dbo.rl_ms_page").await;
    run(conn, "CREATE TABLE dbo.rl_ms_page (a INT NOT NULL, b NVARCHAR(10) NOT NULL, doc NVARCHAR(200) NULL, PRIMARY KEY (a, b))", 10)
        .await
        .unwrap();
    run(
        conn,
        "INSERT INTO dbo.rl_ms_page VALUES (1, N'x', N'{\"k\":\"v\"}'), (1, N'y', NULL), \
         (2, N'x', N'[\"p\",\"q\"]'), (3, N'x', NULL), (4, N'o''k', NULL)",
        10,
    )
    .await
    .unwrap();
    let d = Dialect::SqlServer;
    let ids = |events: &[QueryEvent]| -> Vec<String> {
        rows(events)
            .iter()
            .map(|r| format!("{}{}", r[0], r[1]))
            .collect()
    };

    // Offset paging with a sort.
    let sort = SortSpec {
        column: "a".into(),
        direction: SortDirection::Desc,
    };
    let sql = build_table_query(
        d,
        Some("dbo"),
        "rl_ms_page",
        &[],
        Some(&sort),
        Some(2),
        Some(1),
    );
    let got = ids(&run(conn, &sql, 10).await.unwrap());
    assert_eq!(got.len(), 2, "{sql}");

    // Paging without any sort still has the ORDER BY T-SQL demands.
    let sql = build_table_query(d, Some("dbo"), "rl_ms_page", &[], None, Some(3), None);
    assert_eq!(
        run(conn, &sql, 10).await.map(|e| rows(&e).len()).unwrap(),
        3,
        "{sql}"
    );

    // Keyset paging over a composite key.
    let keys = vec!["a".to_string(), "b".to_string()];
    let after = vec!["1".to_string(), "x".to_string()];
    let sql = rewrite_query_keyset(
        d,
        "SELECT * FROM dbo.rl_ms_page",
        &[],
        &keys,
        Some(&after),
        2,
    );
    let got = ids(&run(conn, &sql, 10).await.unwrap());
    assert_eq!(got, ["1y", "2x"], "{sql}");

    // Filters: text match with an apostrophe, JSON path, JSON array item.
    let filter = |op, value: &str, column: &str| ColumnFilterSpec {
        column: column.into(),
        op,
        value: value.into(),
    };
    for (f, expect) in [
        (filter(FilterOp::Contains, "o'k", "b"), 1),
        (filter(FilterOp::JsonPath, "k = v", "doc"), 1),
        (filter(FilterOp::HasItem, "q", "doc"), 1),
        (filter(FilterOp::Gt, "1", "a"), 3),
        (filter(FilterOp::IsNull, "", "doc"), 3),
    ] {
        let sql = rowlens_sql::build_table_query(
            d,
            Some("dbo"),
            "rl_ms_page",
            std::slice::from_ref(&f),
            None,
            None,
            None,
        );
        let n = run(conn, &sql, 10).await.map(|e| rows(&e).len());
        assert_eq!(n.as_ref().ok(), Some(&expect), "{sql} -> {n:?}");
    }
    drop_table(conn, "dbo.rl_ms_page").await;
}

/// T-SQL has no read-only session: the driver itself refuses writes.
#[tokio::test]
async fn read_only_connections_refuse_writes() {
    let _turn = turn().await;
    let Some(rw) = connect_env(VAR).await else {
        return;
    };
    drop_table(&*rw, "dbo.rl_ms_ro").await;
    run(&*rw, "CREATE TABLE dbo.rl_ms_ro (id INT)", 10)
        .await
        .unwrap();
    run(&*rw, "INSERT INTO dbo.rl_ms_ro VALUES (1)", 10)
        .await
        .unwrap();

    let mut config =
        rowlens_core::ConnectionConfig::from_url(&std::env::var(VAR).unwrap()).unwrap();
    config.read_only = true;
    let ro = common::connect(&config).await.unwrap();
    for sql in [
        "INSERT INTO dbo.rl_ms_ro VALUES (2)",
        "SELECT 1; DELETE FROM dbo.rl_ms_ro",
        "SELECT * INTO dbo.rl_ms_ro2 FROM dbo.rl_ms_ro",
        "EXEC('DROP TABLE dbo.rl_ms_ro')",
        "WITH x AS (SELECT * FROM dbo.rl_ms_ro) DELETE FROM x",
        "DROP TABLE dbo.rl_ms_ro",
    ] {
        let e = run(&*ro, sql, 10).await.unwrap_err().to_string();
        assert!(e.contains("read-only"), "{sql}: {e}");
    }
    let e = run_params(
        &*ro,
        "INSERT INTO dbo.rl_ms_ro VALUES (@P1)",
        &[Value::Int(3)],
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("read-only"), "{e}");
    // Reading, browsing and transactions still work.
    assert_eq!(
        scalar(&*ro, "SELECT COUNT(*) FROM dbo.rl_ms_ro").await,
        Value::Int(1)
    );
    run(&*ro, ro.begin_statement(), 10).await.unwrap();
    run(&*ro, "ROLLBACK", 10).await.unwrap();
    assert!(!ro.list_columns("dbo").await.unwrap().is_empty());
    drop_table(&*rw, "dbo.rl_ms_ro").await;
}

fn table(events: Vec<QueryEvent>) -> (Vec<Column>, Vec<Row>) {
    let (mut cols, mut rows) = (Vec::new(), Vec::new());
    for event in events {
        match event {
            QueryEvent::Columns(c) => cols = c,
            QueryEvent::Rows(r) => rows.extend(r),
            QueryEvent::Done { .. } => {}
        }
    }
    (cols, rows)
}

/// Every dashboard query runs, and gives the columns the app reads.
#[tokio::test]
async fn dashboard_queries_run() {
    let _turn = turn().await;
    use rowlens_drivers::dashboard as d;
    let kind = DriverKind::SqlServer;
    let Some(conn) = connect_env("ROWLENS_TEST_MSSQL_URL").await else {
        return;
    };
    let Some(other) = connect_env("ROWLENS_TEST_MSSQL_URL").await else {
        return;
    };
    for db in [None, Some("master")] {
        let (cols, rows) = table(
            run(&*conn, &d::sqlserver_counters_sql(db), 10)
                .await
                .unwrap(),
        );
        let get = |name: &str| {
            let i = cols.iter().position(|c| c.name == name).unwrap();
            rows[0][i].display().parse::<i64>().unwrap_or(-1)
        };
        assert!(get("uptime_sec") > 0);
        assert!(get("tup_fetched") > 0, "{db:?}");
        println!("{db:?}: {:?}", rows[0]);
        for sql in [
            d::session_counts_sql_for(kind, db).unwrap(),
            d::prepared_xacts_sql_for(kind, db).unwrap(),
            d::list_processes_sql_for(kind, db),
        ] {
            run(&*conn, &sql, 100)
                .await
                .unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
    }
    // A lock held by another session is listed with its table.
    run(&*other, "DROP TABLE IF EXISTS rl_dash_t", 1)
        .await
        .unwrap();
    run(&*other, "CREATE TABLE rl_dash_t (id int)", 1)
        .await
        .unwrap();
    run(&*other, "BEGIN TRANSACTION", 1).await.unwrap();
    run(&*other, "INSERT INTO rl_dash_t VALUES (1)", 1)
        .await
        .unwrap();
    let sql = d::locks_sql_for(kind, Some("master")).unwrap();
    let (_, rows) = table(run(&*conn, &sql, 200).await.unwrap());
    assert!(
        rows.iter()
            .any(|r| r.iter().any(|v| v.display() == "rl_dash_t")),
        "{rows:?}"
    );
    run(&*other, "ROLLBACK", 1).await.unwrap();
    run(&*other, "DROP TABLE rl_dash_t", 1).await.unwrap();
}

#[tokio::test]
async fn join_suggestions_run() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    check_join_suggestions(&*conn, "jms_run").await;
}

#[tokio::test]
async fn join_conditions_run() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    check_join_conditions(&*conn, "jcond").await;
}

#[tokio::test]
async fn join_suggestions_run_on_a_complex_schema() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    check_joins_of_a_complex_schema(&*conn, "jx").await;
}

#[tokio::test]
async fn join_suggestions_cross_schemas() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    check_joins_across_schemas(&*conn, "jcs").await;
}

#[tokio::test]
async fn join_suggestions_after_table_hints() {
    let _turn = turn().await;
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    check_joins_after_table_hints(&*conn, "jh").await;
}
