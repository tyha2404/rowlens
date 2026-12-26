//! Compatibility tests: servers that speak the PostgreSQL or MySQL protocol
//! but are not PostgreSQL or MySQL (CockroachDB, TiDB...). They run the same
//! driver, so these tests check that everything the app relies on (version,
//! listing, DDL/DML, transactions, parameters, foreign keys) works there.
//!
//! Run `scripts/test-db.sh compat` (or start the containers yourself) and set
//! `ROWLENS_TEST_COCKROACH_URL` / `ROWLENS_TEST_TIDB_URL`. Without them the
//! tests print a notice and pass.

mod common;

use common::*;
use rowlens_core::{Connection, ConnectionConfig, DriverKind, Product, TableKind, Value};

async fn connect(var: &str) -> Option<(std::sync::Arc<dyn Connection>, ConnectionConfig)> {
    let url = std::env::var(var).ok().or_else(|| {
        eprintln!("{var} not set; skipping integration test");
        None
    })?;
    let config = ConnectionConfig::from_url(&url).expect("valid URL");
    let conn = common::connect(&config).await.expect("connect");
    Some((conn, config))
}

/// What every SQL product must do: version, ping, DDL, DML, rows, listing.
async fn basics(conn: &dyn Connection, schema: &str, product: Product) {
    conn.ping().await.unwrap();
    let version = conn.server_version().await.unwrap();
    assert_eq!(
        Product::detect(product.kind(), &version),
        Some(product),
        "version string: {version}"
    );

    run(conn, "DROP TABLE IF EXISTS rl_compat_child", 10)
        .await
        .unwrap();
    run(conn, "DROP TABLE IF EXISTS rl_compat_parent", 10)
        .await
        .unwrap();
    run(
        conn,
        "CREATE TABLE rl_compat_parent (id INT PRIMARY KEY, name VARCHAR(40))",
        10,
    )
    .await
    .unwrap();
    run(
        conn,
        "CREATE TABLE rl_compat_child (id INT PRIMARY KEY, parent_id INT, \
         FOREIGN KEY (parent_id) REFERENCES rl_compat_parent (id))",
        10,
    )
    .await
    .unwrap();
    let inserted = run(
        conn,
        "INSERT INTO rl_compat_parent VALUES (1, 'a'), (2, 'b')",
        10,
    )
    .await
    .unwrap();
    assert_eq!(rows_affected(&inserted), Some(2));
    run(conn, "INSERT INTO rl_compat_child VALUES (10, 1)", 10)
        .await
        .unwrap();

    let events = run(
        conn,
        "SELECT id, name FROM rl_compat_parent ORDER BY id",
        10,
    )
    .await
    .unwrap();
    let got = rows(&events);
    assert_eq!(got.len(), 2);
    assert_eq!(got[1][1], Value::Text("b".into()));

    let schemas = conn.list_schemas().await.unwrap();
    assert!(schemas.iter().any(|s| s == schema), "{schemas:?}");
    let tables = conn.list_tables(schema).await.unwrap();
    for name in ["rl_compat_parent", "rl_compat_child"] {
        let t = tables.iter().find(|t| t.name == name).unwrap_or_else(|| {
            panic!(
                "{name} missing from {:?}",
                tables.iter().map(|t| &t.name).collect::<Vec<_>>()
            )
        });
        assert_eq!(t.kind, TableKind::Table);
    }
    let columns = conn.list_columns(schema).await.unwrap();
    let child_cols: Vec<_> = columns
        .iter()
        .filter(|c| c.table == "rl_compat_child")
        .collect();
    assert_eq!(child_cols.len(), 2);
    assert!(child_cols.iter().any(|c| c.name == "id" && c.primary_key));
    let fks = conn.list_foreign_keys(schema).await.unwrap();
    assert!(
        fks.iter().any(|f| f.source_table == "rl_compat_child"
            && f.source_column == "parent_id"
            && f.target_table == "rl_compat_parent"),
        "{fks:?}"
    );
    // A foreign key is attached to its column, which the grid uses for FK jumps.
    assert!(
        columns
            .iter()
            .any(|c| c.table == "rl_compat_child" && c.name == "parent_id")
    );

    // PostgreSQL-protocol servers have several databases per server, each
    // needing its own session; MySQL-protocol ones treat a database as a
    // schema, so they list none here.
    let dbs = conn.list_databases().await.unwrap();
    if product.kind() == DriverKind::Postgres {
        assert!(!dbs.is_empty());
        assert!(conn.current_database().await.unwrap().is_some());
    } else {
        assert!(dbs.is_empty());
    }

    // A transaction that is rolled back leaves nothing behind.
    run(conn, conn.begin_statement(), 10).await.unwrap();
    run(conn, "INSERT INTO rl_compat_parent VALUES (3, 'c')", 10)
        .await
        .unwrap();
    run(conn, "ROLLBACK", 10).await.unwrap();
    let events = run(conn, "SELECT count(*) FROM rl_compat_parent", 10)
        .await
        .unwrap();
    assert_eq!(rows(&events)[0][0].to_string(), "2");

    // Errors carry a message, not a panic.
    assert!(run(conn, "SELEC nope", 10).await.is_err());

    run(conn, "DROP TABLE rl_compat_child", 10).await.unwrap();
    run(conn, "DROP TABLE rl_compat_parent", 10).await.unwrap();
}

#[tokio::test]
async fn cockroachdb_works_through_the_postgres_driver() {
    let Some((conn, config)) = connect("ROWLENS_TEST_COCKROACH_URL").await else {
        return;
    };
    assert_eq!(config.product(), Product::CockroachDb);
    assert_eq!(config.kind, DriverKind::Postgres);
    basics(&*conn, "public", Product::CockroachDb).await;
}

#[tokio::test]
async fn tidb_works_through_the_mysql_driver() {
    let Some((conn, config)) = connect("ROWLENS_TEST_TIDB_URL").await else {
        return;
    };
    assert_eq!(config.product(), Product::TiDb);
    assert_eq!(config.kind, DriverKind::MySql);
    let schema = conn.current_database().await.unwrap().unwrap();
    basics(&*conn, &schema, Product::TiDb).await;
}

#[tokio::test]
async fn join_suggestions_run() {
    for var in ["ROWLENS_TEST_COCKROACH_URL", "ROWLENS_TEST_TIDB_URL"] {
        if let Some((conn, _)) = connect(var).await {
            check_join_suggestions(&*conn, "jc_run").await;
        }
    }
}

#[tokio::test]
async fn join_conditions_run() {
    for var in ["ROWLENS_TEST_COCKROACH_URL", "ROWLENS_TEST_TIDB_URL"] {
        if let Some((conn, _)) = connect(var).await {
            check_join_conditions(&*conn, "jcond").await;
        }
    }
}

#[tokio::test]
async fn join_suggestions_run_on_a_complex_schema() {
    for var in ["ROWLENS_TEST_COCKROACH_URL", "ROWLENS_TEST_TIDB_URL"] {
        if let Some((conn, _)) = connect(var).await {
            check_joins_of_a_complex_schema(&*conn, "jx").await;
        }
    }
}
