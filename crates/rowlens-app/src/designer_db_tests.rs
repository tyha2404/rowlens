//! The table designer's statements against real databases: what the form
//! produces is applied with the same `run_ddl` the Apply button uses, and the
//! rows must still be there. SQLite always runs; the servers when their
//! `ROWLENS_TEST_*_URL` is set.

use std::sync::Arc;

use rowlens_core::{Connection, ConnectionConfig, DriverKind, Value};
use rowlens_meta::{ConstraintKind, Table};

use crate::data_tools::query;
use crate::objects::{run_ddl, statements};
use crate::table_designer::{TableSpec, preview_statements};
use crate::tools::dialect_of;

async fn connect(url: &str) -> Arc<dyn Connection> {
    let config = ConnectionConfig::from_url(url).unwrap();
    rowlens_drivers::connect(&config, None).await.unwrap()
}

async fn sqlite() -> (tempfile::TempDir, Arc<dyn Connection>) {
    let dir = tempfile::tempdir().unwrap();
    let mut config = ConnectionConfig::new(DriverKind::Sqlite);
    config.database = Some(dir.path().join("t.db").display().to_string());
    let conn = rowlens_drivers::connect(&config, None).await.unwrap();
    (dir, conn)
}

async fn exec(conn: &dyn Connection, sql: &str) {
    query(conn, sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

async fn table(conn: &dyn Connection, schema: &str, name: &str) -> Table {
    rowlens_introspect::introspect_table(conn, schema, name)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("no table {name}"))
}

async fn preview(
    conn: &dyn Connection,
    schema: &str,
    old: &Table,
    spec: &TableSpec,
) -> Result<Vec<String>, String> {
    let extras = rowlens_introspect::sqlite_extras(conn, schema)
        .await
        .unwrap()
        .remove(&old.name)
        .unwrap_or_default();
    preview_statements(conn.kind(), schema, Some(old), spec, &extras)
        .map(|s| statements(&s, dialect_of(conn.kind())))
}

async fn apply(conn: &Arc<dyn Connection>, schema: &str, old: &Table, spec: &TableSpec) {
    let stmts = preview(&**conn, schema, old, spec).await.unwrap();
    if let Err(failure) = run_ddl(conn.clone(), stmts.clone()).await {
        panic!("{}: {}\nin {stmts:#?}", conn.kind(), failure.1);
    }
}

async fn cells(conn: &dyn Connection, sql: &str) -> Vec<String> {
    query(conn, sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .into_iter()
        .map(|r| {
            r.iter()
                .map(|v| match v {
                    Value::Null => "NULL".to_owned(),
                    v => v.display().into_owned(),
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

fn on_delete(t: &Table) -> Option<String> {
    t.constraints.iter().find_map(|c| match &c.kind {
        ConstraintKind::ForeignKey { on_delete, .. } => on_delete.clone(),
        _ => None,
    })
}

/// Rename a key column, a foreign key column, one used by a check and two
/// swapped columns, together with another change; all the data must survive.
async fn rename_round_trip(conn: Arc<dyn Connection>, schema: &str) {
    let c = &*conn;
    let kind = c.kind();
    for t in ["rl_des_child", "rl_des_parent"] {
        exec(c, &format!("DROP TABLE IF EXISTS {t}")).await;
    }
    exec(
        c,
        "CREATE TABLE rl_des_parent (id INTEGER NOT NULL PRIMARY KEY)",
    )
    .await;
    exec(
        c,
        "CREATE TABLE rl_des_child (id INTEGER NOT NULL PRIMARY KEY, parent_id INTEGER, \
         qty INTEGER, a VARCHAR(20), b VARCHAR(20), gone VARCHAR(20), \
         CONSTRAINT rl_des_qty CHECK (qty > 0), \
         CONSTRAINT rl_des_fk FOREIGN KEY (parent_id) REFERENCES rl_des_parent (id) \
         ON DELETE CASCADE)",
    )
    .await;
    exec(c, "CREATE INDEX rl_des_ix ON rl_des_child (qty)").await;
    exec(c, "INSERT INTO rl_des_parent VALUES (1)").await;
    exec(
        c,
        "INSERT INTO rl_des_child VALUES (10, 1, 5, 'left', 'right', 'x')",
    )
    .await;

    let old = table(c, schema, "rl_des_child").await;
    assert_eq!(on_delete(&old).as_deref(), Some("CASCADE"), "{kind}");
    let mut spec = TableSpec::from_table(&old);
    let ix = |n: &str| old.columns.iter().position(|c| c.name == n).unwrap();
    spec.columns[ix("id")].name = "child_id".into();
    spec.columns[ix("parent_id")].name = "owner_id".into();
    spec.columns[ix("qty")].name = "amount".into();
    spec.columns[ix("a")].name = "b".into();
    spec.columns[ix("b")].name = "a".into();
    spec.columns[ix("a")].type_name = "varchar(40)".into();
    spec.columns.remove(ix("gone"));
    apply(&conn, schema, &old, &spec).await;

    assert_eq!(
        cells(
            c,
            "SELECT child_id, owner_id, amount, a, b FROM rl_des_child"
        )
        .await,
        ["10|1|5|right|left"],
        "{kind}"
    );
    let new = table(c, schema, "rl_des_child").await;
    assert_eq!(new.columns.len(), 5, "{kind}: {new:#?}");
    assert_eq!(on_delete(&new).as_deref(), Some("CASCADE"), "{kind}");
    assert_eq!(new.indexes[0].columns, ["amount"], "{kind}");
    // The check still works, under the new name.
    assert!(
        query(
            c,
            "INSERT INTO rl_des_child (child_id, amount) VALUES (11, 0)"
        )
        .await
        .is_err(),
        "{kind}: the check is gone"
    );
    // Nothing left to change: the form and the table agree.
    let again = preview(c, schema, &new, &TableSpec::from_table(&new))
        .await
        .unwrap();
    assert!(again.is_empty(), "{kind}: {again:#?}");

    // The cascade is real, not only reported.
    exec(c, "DELETE FROM rl_des_parent").await;
    assert_eq!(
        cells(c, "SELECT count(*) FROM rl_des_child").await,
        ["0"],
        "{kind}"
    );
    exec(c, "DROP TABLE rl_des_child").await;
    exec(c, "DROP TABLE rl_des_parent").await;
}

#[tokio::test]
async fn sqlite_renames_keep_the_data() {
    let (_dir, conn) = sqlite().await;
    rename_round_trip(conn, "main").await;
}

#[tokio::test]
async fn postgres_renames_keep_the_data() {
    let Ok(url) = std::env::var("ROWLENS_TEST_PG_URL") else {
        return;
    };
    rename_round_trip(connect(&url).await, "public").await;
}

#[tokio::test]
async fn mysql_renames_keep_the_data() {
    let Ok(url) = std::env::var("ROWLENS_TEST_MYSQL_URL") else {
        return;
    };
    let conn = connect(&url).await;
    let schema = conn.current_schema().await.unwrap().unwrap();
    rename_round_trip(conn, &schema).await;
}

#[tokio::test]
async fn sqlserver_renames_keep_the_data() {
    let Ok(url) = std::env::var("ROWLENS_TEST_MSSQL_URL") else {
        return;
    };
    rename_round_trip(connect(&url).await, "dbo").await;
}

/// A type change rebuilds a SQLite table: referencing rows, triggers and the
/// indexes the model cannot describe must all come through.
#[tokio::test]
async fn sqlite_rebuild_loses_nothing() {
    let (_dir, conn) = sqlite().await;
    let c = &*conn;
    for sql in [
        "PRAGMA foreign_keys = ON",
        "CREATE TABLE p (id INTEGER PRIMARY KEY, v TEXT, n INTEGER)",
        "CREATE TABLE k (id INTEGER PRIMARY KEY, p_id INTEGER REFERENCES p (id) ON DELETE CASCADE ON UPDATE SET NULL)",
        "CREATE TABLE log (m TEXT)",
        "CREATE INDEX p_part ON p (v) WHERE n > 1",
        "CREATE INDEX p_expr ON p (lower(v))",
        "CREATE INDEX p_desc ON p (n DESC)",
        "CREATE TRIGGER p_ai AFTER INSERT ON p BEGIN INSERT INTO log VALUES (NEW.v); END",
        "CREATE VIEW pv AS SELECT v FROM p",
        "INSERT INTO p VALUES (1, 'one', 1), (2, 'two', 2)",
        "INSERT INTO k VALUES (1, 1), (2, 2)",
    ] {
        exec(c, sql).await;
    }
    let old = table(c, "main", "p").await;
    let mut spec = TableSpec::from_table(&old);
    spec.columns[1].type_name = "VARCHAR(50)".into();
    apply(&conn, "main", &old, &spec).await;

    assert_eq!(cells(c, "SELECT count(*) FROM p").await, ["2"]);
    assert_eq!(cells(c, "SELECT count(*) FROM k").await, ["2"], "cascaded");
    assert_eq!(cells(c, "PRAGMA foreign_keys").await, ["1"]);
    let sql = cells(
        c,
        "SELECT sql FROM sqlite_master WHERE type IN ('index', 'trigger') AND sql IS NOT NULL",
    )
    .await
    .join("\n");
    for part in ["WHERE n > 1", "lower(v)", "n DESC", "CREATE TRIGGER p_ai"] {
        assert!(sql.contains(part), "{part} is gone:\n{sql}");
    }
    exec(c, "INSERT INTO p VALUES (3, 'three', 3)").await;
    assert_eq!(
        cells(c, "SELECT m FROM log ORDER BY rowid").await,
        ["one", "two", "three"]
    );
    assert_eq!(cells(c, "SELECT count(*) FROM pv").await, ["3"]);

    // The child's own rebuild keeps its referential actions.
    let old = table(c, "main", "k").await;
    let mut spec = TableSpec::from_table(&old);
    spec.columns[1].type_name = "BIGINT".into();
    apply(&conn, "main", &old, &spec).await;
    exec(c, "DELETE FROM p WHERE id = 1").await;
    assert_eq!(cells(c, "SELECT id FROM k").await, ["2"]);
    exec(c, "UPDATE p SET id = 20 WHERE id = 2").await;
    assert_eq!(cells(c, "SELECT p_id FROM k").await, ["NULL"]);

    // Generated columns cannot be carried over: refused, nothing changes.
    exec(c, "CREATE TABLE g (a INTEGER, b INTEGER AS (a * 2) STORED)").await;
    let old = table(c, "main", "g").await;
    let mut spec = TableSpec::from_table(&old);
    spec.columns[0].type_name = "TEXT".into();
    let err = preview(c, "main", &old, &spec).await.unwrap_err();
    assert!(err.contains("generated columns"), "{err}");
}

/// Every type the designer offers for SQL Server is one the server accepts.
#[tokio::test]
async fn sqlserver_accepts_the_offered_types() {
    let Ok(url) = std::env::var("ROWLENS_TEST_MSSQL_URL") else {
        eprintln!("skipping: ROWLENS_TEST_MSSQL_URL is not set");
        return;
    };
    let conn = connect(&url).await;
    for ty in crate::pick::SQL_SERVER_TYPES {
        exec(&*conn, "DROP TABLE IF EXISTS rl_des_types").await;
        exec(&*conn, &format!("CREATE TABLE rl_des_types (c {ty})")).await;
    }
    exec(&*conn, "DROP TABLE IF EXISTS rl_des_types").await;
}
