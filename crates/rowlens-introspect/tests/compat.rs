//! Introspection against servers that speak the PostgreSQL / MySQL protocol
//! without being PostgreSQL / MySQL (CockroachDB, TiDB). Uses only the
//! schema features they have in common with the originals; the full
//! per-driver fixtures stay in `postgres.rs` and `mysql.rs`.
//!
//! `ROWLENS_TEST_COCKROACH_URL` / `ROWLENS_TEST_TIDB_URL`; skipped when unset.

mod common;

use common::*;
use rowlens_core::{Connection, DriverKind};
use rowlens_introspect::{introspect_schema, introspect_table};
use rowlens_meta::ConstraintKind;
use rowlens_sql::Dialect;

const FIXTURE: &str = r#"
CREATE TABLE customers (
    id integer NOT NULL,
    email varchar(200) NOT NULL,
    name varchar(100) NOT NULL DEFAULT 'anon',
    referrer_id integer,
    PRIMARY KEY (id),
    CONSTRAINT customers_email_key UNIQUE (email),
    CONSTRAINT customers_referrer_fk FOREIGN KEY (referrer_id) REFERENCES customers (id)
);
CREATE TABLE orders (
    id integer NOT NULL,
    customer_id integer NOT NULL,
    total decimal(12,2),
    PRIMARY KEY (id),
    CONSTRAINT orders_customer_fk FOREIGN KEY (customer_id) REFERENCES customers (id)
);
CREATE INDEX orders_total_idx ON orders (total);
CREATE VIEW big_orders AS SELECT id, total FROM orders WHERE total > 100;
"#;

async fn check(conn: &dyn Connection, dialect: Dialect, schema: &str) {
    exec_script(conn, dialect, FIXTURE).await;
    let model = introspect_schema(conn, schema).await.unwrap();

    let customers = table(&model, "customers");
    let cols: Vec<_> = customers.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["id", "email", "name", "referrer_id"]);
    // MySQL marks the column; PostgreSQL only has the PRIMARY KEY constraint.
    if conn.kind() == DriverKind::MySql {
        assert!(customers.columns[0].primary_key);
    }
    assert!(!customers.columns[1].nullable);
    assert!(customers.columns[3].nullable);
    assert!(
        customers.columns[2]
            .default
            .as_deref()
            .is_some_and(|d| d.contains("anon")),
        "default: {:?}",
        customers.columns[2].default
    );
    assert!(customers.constraints.iter().any(|c| matches!(
        &c.kind,
        ConstraintKind::PrimaryKey { columns } if columns == &["id"]
    )));
    assert!(customers.constraints.iter().any(|c| matches!(
        &c.kind,
        ConstraintKind::Unique { columns } if columns == &["email"]
    )));
    assert!(
        customers
            .constraints
            .iter()
            .any(|c| matches!(&c.kind, ConstraintKind::ForeignKey { .. })
                && c.name == "customers_referrer_fk"),
        "constraints: {:#?}",
        customers.constraints
    );

    let orders = table(&model, "orders");
    assert!(
        orders
            .indexes
            .iter()
            .any(|i| i.name == "orders_total_idx" && i.columns == ["total"]),
        "indexes: {:#?}",
        orders.indexes
    );
    assert!(model.views.iter().any(|v| v.name == "big_orders"));

    let one = introspect_table(conn, schema, "orders").await.unwrap();
    assert_eq!(one.as_ref(), Some(orders));
    assert_eq!(introspect_table(conn, schema, "nope").await.unwrap(), None);
    assert_eq!(
        introspect_table(conn, schema, "big_orders").await.unwrap(),
        None
    );
}

async fn drop_fixture(conn: &dyn Connection) {
    for sql in [
        "DROP VIEW IF EXISTS big_orders",
        "DROP TABLE IF EXISTS orders",
        "DROP TABLE IF EXISTS customers",
    ] {
        let _ = try_exec(conn, sql).await;
    }
}

#[tokio::test]
async fn cockroachdb_is_introspected_like_postgres() {
    let Some(conn) = connect_env("ROWLENS_TEST_COCKROACH_URL").await else {
        return;
    };
    let conn = &*conn;
    assert_eq!(conn.kind(), DriverKind::Postgres);
    drop_fixture(conn).await;
    with_cleanup(check(conn, Dialect::Postgres, "public"), drop_fixture(conn)).await;
}

#[tokio::test]
async fn tidb_is_introspected_like_mysql() {
    let Some(conn) = connect_env("ROWLENS_TEST_TIDB_URL").await else {
        return;
    };
    let conn = &*conn;
    assert_eq!(conn.kind(), DriverKind::MySql);
    let schema = conn.current_schema().await.unwrap().unwrap();
    drop_fixture(conn).await;
    with_cleanup(check(conn, Dialect::MySql, &schema), drop_fixture(conn)).await;
}
