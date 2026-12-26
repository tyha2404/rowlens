//! SQL Server introspection against a live server (`ROWLENS_TEST_MSSQL_URL`,
//! see `scripts/test-db.sh mssql`); skipped when unset.

mod common;

use common::*;
use rowlens_core::{Connection, DriverKind};
use rowlens_introspect::{introspect_schema, introspect_table};
use rowlens_meta::{ConstraintKind, RoutineKind, generate_table_ddl};
use rowlens_sql::Dialect;

const FIXTURE: &str = r#"
CREATE TABLE dbo.rl_ix_customers (
    id int IDENTITY(1,1) NOT NULL,
    email nvarchar(200) NOT NULL,
    name nvarchar(100) NOT NULL CONSTRAINT df_rl_ix_name DEFAULT N'anon',
    balance decimal(12,2) NULL,
    referrer_id int NULL,
    CONSTRAINT pk_rl_ix_customers PRIMARY KEY (id),
    CONSTRAINT uq_rl_ix_email UNIQUE (email),
    CONSTRAINT fk_rl_ix_referrer FOREIGN KEY (referrer_id) REFERENCES dbo.rl_ix_customers (id),
    CONSTRAINT ck_rl_ix_balance CHECK (balance >= 0)
);
CREATE TABLE dbo.rl_ix_orders (
    order_no int NOT NULL,
    line int NOT NULL,
    customer_id int NOT NULL,
    total money NULL,
    CONSTRAINT pk_rl_ix_orders PRIMARY KEY (order_no, line),
    CONSTRAINT fk_rl_ix_orders_customer FOREIGN KEY (customer_id) REFERENCES dbo.rl_ix_customers (id)
);
CREATE INDEX ix_rl_ix_orders_total ON dbo.rl_ix_orders (total DESC);
CREATE UNIQUE INDEX ux_rl_ix_orders_cust ON dbo.rl_ix_orders (customer_id, order_no);
CREATE VIEW dbo.rl_ix_big_orders AS SELECT order_no, total FROM dbo.rl_ix_orders WHERE total > 100;
CREATE PROCEDURE dbo.rl_ix_touch @id int, @n int OUTPUT AS BEGIN SET @n = @id + 1; END;
CREATE FUNCTION dbo.rl_ix_double(@x int) RETURNS int AS BEGIN RETURN @x * 2; END;
CREATE TRIGGER dbo.rl_ix_orders_trg ON dbo.rl_ix_orders AFTER INSERT AS BEGIN SET NOCOUNT ON; END;
"#;

async fn drop_fixture(conn: &dyn Connection) {
    for sql in [
        "DROP TRIGGER IF EXISTS dbo.rl_ix_orders_trg",
        "DROP FUNCTION IF EXISTS dbo.rl_ix_double",
        "DROP PROCEDURE IF EXISTS dbo.rl_ix_touch",
        "DROP VIEW IF EXISTS dbo.rl_ix_big_orders",
        "DROP TABLE IF EXISTS dbo.rl_ix_orders",
        "DROP TABLE IF EXISTS dbo.rl_ix_customers",
    ] {
        let _ = try_exec(conn, sql).await;
    }
}

async fn check(conn: &dyn Connection) {
    exec_script(conn, Dialect::SqlServer, FIXTURE).await;
    let model = introspect_schema(conn, "dbo").await.unwrap();

    let customers = table(&model, "rl_ix_customers");
    let cols: Vec<_> = customers.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["id", "email", "name", "balance", "referrer_id"]);
    assert!(customers.columns[0].primary_key && customers.columns[0].auto_increment);
    assert_eq!(customers.columns[1].type_name, "nvarchar(200)");
    assert!(!customers.columns[1].nullable && customers.columns[3].nullable);
    assert_eq!(customers.columns[3].type_name, "decimal(12,2)");
    assert!(
        customers.columns[2]
            .default
            .as_deref()
            .is_some_and(|d| d.contains("anon")),
        "default: {:?}",
        customers.columns[2].default
    );
    let has = |name: &str, f: &dyn Fn(&ConstraintKind) -> bool| {
        customers
            .constraints
            .iter()
            .any(|c| c.name == name && f(&c.kind))
    };
    assert!(has("pk_rl_ix_customers", &|k| matches!(
        k, ConstraintKind::PrimaryKey { columns } if columns == &["id"]
    )));
    assert!(has("uq_rl_ix_email", &|k| matches!(
        k, ConstraintKind::Unique { columns } if columns == &["email"]
    )));
    assert!(
        has("fk_rl_ix_referrer", &|k| matches!(
            k,
            ConstraintKind::ForeignKey { columns, ref_schema: None, ref_table, ref_columns, .. }
                if columns == &["referrer_id"] && ref_table == "rl_ix_customers" && ref_columns == &["id"]
        )),
        "{:#?}",
        customers.constraints
    );
    assert!(has("ck_rl_ix_balance", &|k| matches!(
        k, ConstraintKind::Check { expression } if expression.contains("balance")
    )));

    let orders = table(&model, "rl_ix_orders");
    assert!(orders.constraints.iter().any(|c| matches!(
        &c.kind, ConstraintKind::PrimaryKey { columns } if columns == &["order_no", "line"]
    )));
    let ix = |name: &str| orders.indexes.iter().find(|i| i.name == name);
    assert_eq!(
        ix("ix_rl_ix_orders_total").map(|i| (i.unique, i.columns.clone())),
        Some((false, vec!["total".into()]))
    );
    assert_eq!(
        ix("ux_rl_ix_orders_cust").map(|i| (i.unique, i.columns.clone())),
        Some((true, vec!["customer_id".into(), "order_no".into()]))
    );
    // A key's own index is reported only as the constraint.
    assert!(ix("pk_rl_ix_orders").is_none());

    let view = model
        .views
        .iter()
        .find(|v| v.name == "rl_ix_big_orders")
        .expect("view");
    assert!(
        view.definition.to_ascii_uppercase().starts_with("SELECT"),
        "{}",
        view.definition
    );
    assert!(
        !view.definition.contains("dbo."),
        "own schema stripped: {}",
        view.definition
    );

    let proc = model
        .routines
        .iter()
        .find(|r| r.name == "rl_ix_touch")
        .expect("procedure");
    assert_eq!(proc.kind, RoutineKind::Procedure);
    assert_eq!(proc.signature, "rl_ix_touch(@id int, @n int OUTPUT)");
    assert!(proc.body.to_ascii_uppercase().contains("CREATE PROCEDURE"));
    let func = model
        .routines
        .iter()
        .find(|r| r.name == "rl_ix_double")
        .expect("function");
    assert_eq!(func.kind, RoutineKind::Function);
    assert_eq!(func.signature, "rl_ix_double(@x int) RETURNS int");
    let trg = model
        .triggers
        .iter()
        .find(|t| t.name == "rl_ix_orders_trg")
        .expect("trigger");
    assert_eq!(trg.table, "rl_ix_orders");

    // One table, and the name of a view or a missing table gives nothing.
    let one = introspect_table(conn, "dbo", "rl_ix_orders").await.unwrap();
    assert_eq!(one.as_ref(), Some(orders));
    assert_eq!(introspect_table(conn, "dbo", "nope").await.unwrap(), None);
    assert_eq!(
        introspect_table(conn, "dbo", "rl_ix_big_orders")
            .await
            .unwrap(),
        None
    );

    // The model turns back into T-SQL DDL.
    let ddl = generate_table_ddl(Dialect::SqlServer, Some("dbo"), customers);
    assert!(ddl.contains("[id] int IDENTITY(1,1) NOT NULL"), "{ddl}");
    assert!(ddl.contains("[dbo].[rl_ix_customers]"), "{ddl}");
}

#[tokio::test]
async fn sql_server_is_introspected() {
    let Some(conn) = connect_env("ROWLENS_TEST_MSSQL_URL").await else {
        return;
    };
    let conn = &*conn;
    assert_eq!(conn.kind(), DriverKind::SqlServer);
    drop_fixture(conn).await;
    with_cleanup(check(conn), drop_fixture(conn)).await;
}
