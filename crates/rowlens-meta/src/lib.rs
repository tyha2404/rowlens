//! Database object model, disk-cache serialization, and dialect-aware DDL generation.

mod ddl;
mod diff;
mod types;

pub use ddl::{
    dependency_order, generate_add_constraint_ddl, generate_dml_templates,
    generate_drop_constraint_ddl, generate_drop_table_ddl, generate_dump_ddl,
    generate_partitioned_table_ddl, generate_table_ddl, generate_view_ddl, primary_key_columns,
    qual_name, quote_ident,
};
pub use diff::diff_table;
pub use types::map_type;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaObjects {
    pub schema: String,
    pub tables: Vec<Table>,
    pub views: Vec<View>,
    pub sequences: Vec<Sequence>,
    pub routines: Vec<Routine>,
    pub triggers: Vec<Trigger>,
    /// Partitioning of the partitioned tables, by table name (PostgreSQL and
    /// MySQL / MariaDB; tables that are not partitioned have no entry).
    #[serde(default)]
    pub partitions: std::collections::BTreeMap<String, Partitioning>,
}

/// Which server's syntax the partition bounds are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartitionSource {
    Postgres,
    MySql,
}

/// How one table is partitioned and the partitions it has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Partitioning {
    pub source: PartitionSource,
    /// `RANGE`, `LIST`, `HASH`, `KEY`, `RANGE COLUMNS`, …
    pub method: String,
    /// Partition key: a column list or an expression, as the server reports it.
    pub key: String,
    /// Sub-partitioning (MySQL), e.g. `HASH (id)`.
    pub subpartition: Option<String>,
    pub partitions: Vec<Partition>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Partition {
    /// Name, schema-qualified when the partition lives in another schema.
    pub name: String,
    /// Bound as a SQL clause: `FOR VALUES FROM (…) TO (…)`, `DEFAULT`,
    /// `VALUES LESS THAN (…)`, `VALUES IN (…)`; empty for hash partitions
    /// on MySQL.
    pub bound: String,
    /// Estimated row count (`None` when the server has no estimate).
    pub rows: Option<i64>,
    /// Data plus index size in bytes.
    pub size_bytes: Option<i64>,
    /// The partition is itself partitioned by this (PostgreSQL), e.g. `HASH (id)`.
    pub partitioned_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub indexes: Vec<Index>,
    pub constraints: Vec<Constraint>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub default: Option<String>,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConstraintKind {
    PrimaryKey {
        columns: Vec<String>,
    },
    Unique {
        columns: Vec<String>,
    },
    ForeignKey {
        columns: Vec<String>,
        ref_schema: Option<String>,
        ref_table: String,
        ref_columns: Vec<String>,
    },
    Check {
        expression: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Constraint {
    pub name: String,
    pub kind: ConstraintKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub name: String,
    pub materialized: bool,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sequence {
    pub name: String,
    pub data_type: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoutineKind {
    Function,
    Procedure,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routine {
    pub name: String,
    pub kind: RoutineKind,
    pub signature: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    pub name: String,
    pub table: String,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmlTemplates {
    pub select: String,
    pub insert: String,
    pub update: String,
    pub delete: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rowlens_sql::Dialect;

    #[test]
    fn dump_ddl_moves_foreign_keys_after_the_data() {
        let col = |name: &str, auto: bool| Column {
            name: name.into(),
            type_name: "integer".into(),
            nullable: false,
            default: None,
            primary_key: name == "id",
            auto_increment: auto,
            comment: None,
        };
        let child = Table {
            name: "child".into(),
            columns: vec![col("id", true), col("parent_id", false)],
            indexes: vec![],
            constraints: vec![Constraint {
                name: "child_parent_fk".into(),
                kind: ConstraintKind::ForeignKey {
                    columns: vec!["parent_id".into()],
                    ref_schema: Some("public".into()),
                    ref_table: "parent".into(),
                    ref_columns: vec!["id".into()],
                },
            }],
            comment: None,
        };
        let (header, footer) =
            generate_dump_ddl(Dialect::Postgres, Some("public"), &[&child], true);
        assert!(!header.contains("FOREIGN KEY"), "{header}");
        assert!(
            footer.contains(
                "ALTER TABLE \"public\".\"child\" ADD CONSTRAINT \"child_parent_fk\" FOREIGN KEY"
            ),
            "{footer}"
        );
        assert!(
            footer.contains("pg_get_serial_sequence('\"public\".\"child\"', 'id')"),
            "{footer}"
        );

        // SQLite keeps foreign keys inline and needs no sequence reset.
        let (header, footer) = generate_dump_ddl(Dialect::Sqlite, None, &[&child], true);
        assert!(header.contains("FOREIGN KEY"), "{header}");
        assert!(footer.is_empty(), "{footer}");
    }

    #[test]
    fn partitioned_table_ddl_has_clause_children_and_summary() {
        let tbl = Table {
            name: "events".into(),
            columns: vec![Column {
                name: "at".into(),
                type_name: "date".into(),
                nullable: false,
                default: None,
                primary_key: false,
                auto_increment: false,
                comment: None,
            }],
            indexes: vec![],
            constraints: vec![],
            comment: None,
        };
        let part = |name: &str, bound: &str| Partition {
            name: name.into(),
            bound: bound.into(),
            rows: Some(10),
            size_bytes: Some(2048),
            partitioned_by: None,
        };
        let pg = Partitioning {
            source: PartitionSource::Postgres,
            method: "RANGE".into(),
            key: "at".into(),
            subpartition: None,
            partitions: vec![
                part(
                    "events_2024",
                    "FOR VALUES FROM ('2024-01-01') TO ('2025-01-01')",
                ),
                part("events_default", "DEFAULT"),
            ],
        };
        let ddl =
            generate_partitioned_table_ddl(Dialect::Postgres, Some("public"), &tbl, Some(&pg));
        assert!(ddl.contains(") PARTITION BY RANGE (at);"), "{ddl}");
        assert!(
            ddl.contains("CREATE TABLE \"public\".\"events_2024\" PARTITION OF \"public\".\"events\" FOR VALUES FROM"),
            "{ddl}"
        );
        assert!(
            ddl.contains("PARTITION OF \"public\".\"events\" DEFAULT;"),
            "{ddl}"
        );
        assert!(
            ddl.contains("-- Partitioned by RANGE (at): 2 partition(s)"),
            "{ddl}"
        );
        assert!(ddl.contains("events_2024: ~10 rows, 2.0 KB"), "{ddl}");
        // Bounds written for another server are not applied.
        let my = generate_partitioned_table_ddl(Dialect::MySql, Some("db"), &tbl, Some(&pg));
        assert!(!my.contains("PARTITION"), "{my}");

        let mysql = Partitioning {
            source: PartitionSource::MySql,
            method: "RANGE".into(),
            key: "year(`at`)".into(),
            subpartition: None,
            partitions: vec![
                part("p0", "VALUES LESS THAN (2024)"),
                part("pmax", "VALUES LESS THAN (MAXVALUE)"),
            ],
        };
        let my = generate_partitioned_table_ddl(Dialect::MySql, Some("db"), &tbl, Some(&mysql));
        assert!(my.contains(") PARTITION BY RANGE (year(`at`)) (\n    PARTITION `p0` VALUES LESS THAN (2024),\n    PARTITION `pmax` VALUES LESS THAN (MAXVALUE)\n);"), "{my}");
    }

    #[test]
    fn generates_table_ddl_and_dml_for_dialects() {
        let tbl = Table {
            name: "orders".into(),
            columns: vec![
                Column {
                    name: "id".into(),
                    type_name: "integer".into(),
                    nullable: false,
                    default: None,
                    primary_key: true,
                    auto_increment: true,
                    comment: None,
                },
                Column {
                    name: "total".into(),
                    type_name: "numeric".into(),
                    nullable: false,
                    default: Some("0".into()),
                    primary_key: false,
                    auto_increment: false,
                    comment: None,
                },
            ],
            indexes: vec![Index {
                name: "idx_orders_total".into(),
                columns: vec!["total".into()],
                unique: false,
            }],
            constraints: vec![],
            comment: None,
        };

        let pg = generate_table_ddl(Dialect::Postgres, Some("public"), &tbl);
        assert!(pg.contains("CREATE TABLE \"public\".\"orders\""));
        assert!(pg.contains("PRIMARY KEY (\"id\")"));
        assert!(pg.contains("CREATE INDEX \"idx_orders_total\""));

        let my = generate_table_ddl(Dialect::MySql, Some("shop"), &tbl);
        assert!(my.contains("CREATE TABLE `shop`.`orders`"));
        assert!(my.contains("AUTO_INCREMENT"));

        let dml = generate_dml_templates(Dialect::Sqlite, None, &tbl);
        assert_eq!(dml.select, "SELECT \"id\", \"total\" FROM \"orders\";");
        assert_eq!(
            dml.update,
            "UPDATE \"orders\" SET \"total\" = ? WHERE \"id\" = ?;"
        );
    }
}
