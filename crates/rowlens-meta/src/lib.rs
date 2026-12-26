//! Database object model, disk-cache serialization, and dialect-aware DDL generation.

mod ddl;
mod diff;
mod types;

pub use ddl::{
    dependency_order, generate_add_constraint_ddl, generate_dml_templates,
    generate_drop_constraint_ddl, generate_drop_table_ddl, generate_dump_ddl, generate_dump_views,
    generate_partitioned_table_ddl, generate_table_ddl, generate_view_ddl, primary_key_columns,
    qual_name, quote_ident,
};
pub use diff::{
    SqliteExtras, diff_table, diff_table_renamed, finish_sqlite_rebuild, rename_in_expression,
};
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
    /// Its own partitions when `partitioned_by` is set, nested the same way.
    #[serde(default)]
    pub children: Vec<Partition>,
}

impl Partition {
    /// The bound in a few words for a tree row: `2025-01-01 → 2026-01-01`,
    /// `in click, view`, `< 2024`, `hash 0 of 4`, `default`. Anything else is
    /// returned as the server wrote it.
    pub fn short_bound(&self) -> String {
        short_bound(&self.bound)
    }
}

/// See [`Partition::short_bound`].
pub fn short_bound(bound: &str) -> String {
    let b = bound.trim();
    let upper = b.to_ascii_uppercase();
    // `('a', 'b')` → `a, b`: quotes and parentheses only add noise here.
    let unwrap = |s: &str| -> String {
        let s = s.trim();
        let s = s
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or(s);
        s.split(',')
            .map(|v| {
                let v = v.trim();
                v.strip_prefix('\'')
                    .and_then(|v| v.strip_suffix('\''))
                    .unwrap_or(v)
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    if upper == "DEFAULT" {
        return "default".into();
    }
    if let Some(rest) = upper.strip_prefix("FOR VALUES FROM ") {
        let rest_raw = &b[b.len() - rest.len()..];
        if let Some(ix) = rest.find(") TO (") {
            let from = &rest_raw[..=ix];
            let to = &rest_raw[ix + ") TO ".len()..];
            return format!("{} → {}", unwrap(from), unwrap(to));
        }
    }
    if upper.starts_with("FOR VALUES IN ") {
        return format!("in {}", unwrap(&b["FOR VALUES IN ".len()..]));
    }
    if let Some(rest) = upper.strip_prefix("FOR VALUES WITH ") {
        // `(MODULUS 4, REMAINDER 0)`
        let nums: Vec<&str> = rest
            .trim_matches(|c| c == '(' || c == ')')
            .split(',')
            .filter_map(|kv| kv.split_whitespace().nth(1))
            .collect();
        if let [modulus, remainder] = nums.as_slice() {
            return format!("hash {remainder} of {modulus}");
        }
    }
    if upper.starts_with("VALUES LESS THAN ") {
        return format!("< {}", unwrap(&b["VALUES LESS THAN ".len()..]));
    }
    if upper.starts_with("VALUES IN ") {
        return format!("in {}", unwrap(&b["VALUES IN ".len()..]));
    }
    b.to_string()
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
        /// `CASCADE`, `SET NULL`, `SET DEFAULT` or `RESTRICT`; `None` is the
        /// default, `NO ACTION`. See [`fk_action`].
        #[serde(default)]
        on_delete: Option<String>,
        #[serde(default)]
        on_update: Option<String>,
    },
    Check {
        expression: String,
    },
}

/// A referential action as [`ConstraintKind::ForeignKey`] stores it: upper
/// case with single spaces (`SET_NULL` as SQL Server reports it included),
/// `None` for the default `NO ACTION` and for anything unknown.
pub fn fk_action(action: &str) -> Option<String> {
    let a = action
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    matches!(
        a.as_str(),
        "CASCADE" | "SET NULL" | "SET DEFAULT" | "RESTRICT"
    )
    .then_some(a)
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
                    on_delete: None,
                    on_update: None,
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
    fn dump_views_are_created_one_per_statement() {
        let views = [
            View {
                name: "v_paid".into(),
                materialized: false,
                definition: "SELECT * FROM orders WHERE status = 'paid';".into(),
            },
            View {
                name: "v_sum".into(),
                materialized: true,
                definition: "SELECT count(*) FROM orders".into(),
            },
        ];
        let sql = generate_dump_views(Dialect::Postgres, Some("public"), &views);
        assert_eq!(
            sql,
            "CREATE VIEW \"public\".\"v_paid\" AS\nSELECT * FROM orders WHERE status = 'paid';\n\n\
             CREATE MATERIALIZED VIEW \"public\".\"v_sum\" AS\nSELECT count(*) FROM orders;\n\n"
        );
        assert!(generate_dump_views(Dialect::Sqlite, None, &[]).is_empty());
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
            children: Vec::new(),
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
            ddl.contains("-- Partitioned by RANGE (at): 2 partitions"),
            "{ddl}"
        );
        assert!(ddl.contains("events_2024: ~10 rows, 2.0 KB"), "{ddl}");

        // A partition partitioned again: its partitions follow it, and the
        // summary nests them.
        let mut nested = pg.clone();
        nested.partitions[0].partitioned_by = Some("LIST (kind)".into());
        nested.partitions[0].children = vec![
            part("events_2024_click", "FOR VALUES IN ('click')"),
            Partition {
                rows: Some(1),
                ..part("events_2024_other", "DEFAULT")
            },
        ];
        let ddl =
            generate_partitioned_table_ddl(Dialect::Postgres, Some("public"), &tbl, Some(&nested));
        assert!(
            ddl.contains(
                "PARTITION OF \"public\".\"events\" FOR VALUES FROM ('2024-01-01') TO ('2025-01-01') PARTITION BY LIST (kind);\n\
                 CREATE TABLE \"public\".\"events_2024_click\" PARTITION OF \"public\".\"events_2024\" FOR VALUES IN ('click');\n\
                 CREATE TABLE \"public\".\"events_2024_other\" PARTITION OF \"public\".\"events_2024\" DEFAULT;"
            ),
            "{ddl}"
        );
        assert!(ddl.contains("2 partitions (+2 sub-partitions)"), "{ddl}");
        assert!(
            ddl.contains("\n--     events_2024_other: ~1 row, 2.0 KB"),
            "{ddl}"
        );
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

        // Sub-partitioned: the SUBPARTITION BY clause and the partition list
        // with the sub-partitions named (MySQL needs the list).
        let mut sub = mysql.clone();
        sub.subpartition = Some("HASH (`id`)".into());
        for p in &mut sub.partitions {
            let name = p.name.clone();
            p.children = vec![
                part(&format!("{name}sp0"), ""),
                part(&format!("{name}sp1"), ""),
            ];
        }
        let my = generate_partitioned_table_ddl(Dialect::MySql, Some("db"), &tbl, Some(&sub));
        assert!(
            my.contains(
                ") PARTITION BY RANGE (year(`at`)) SUBPARTITION BY HASH (`id`) (\n    \
                 PARTITION `p0` VALUES LESS THAN (2024) (SUBPARTITION `p0sp0`, SUBPARTITION `p0sp1`),\n    \
                 PARTITION `pmax` VALUES LESS THAN (MAXVALUE) (SUBPARTITION `pmaxsp0`, SUBPARTITION `pmaxsp1`)\n);"
            ),
            "{my}"
        );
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

    #[test]
    fn partition_bounds_read_short() {
        use super::short_bound;
        assert_eq!(
            short_bound("FOR VALUES FROM ('2025-01-01') TO ('2026-01-01')"),
            "2025-01-01 → 2026-01-01"
        );
        assert_eq!(
            short_bound("FOR VALUES FROM (MINVALUE) TO (100)"),
            "MINVALUE → 100"
        );
        assert_eq!(short_bound("FOR VALUES IN ('de', 'fr')"), "in de, fr");
        assert_eq!(
            short_bound("FOR VALUES WITH (modulus 4, remainder 1)"),
            "hash 1 of 4"
        );
        assert_eq!(short_bound("DEFAULT"), "default");
        assert_eq!(short_bound("VALUES LESS THAN (2024)"), "< 2024");
        assert_eq!(short_bound("VALUES LESS THAN (MAXVALUE)"), "< MAXVALUE");
        assert_eq!(short_bound("VALUES IN (1,2,3)"), "in 1, 2, 3");
        assert_eq!(short_bound(""), "");
    }
}
