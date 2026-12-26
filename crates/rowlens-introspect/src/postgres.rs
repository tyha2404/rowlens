//! PostgreSQL (11+) introspection through `pg_catalog`.
//!
//! Covers:
//! - tables: ordinary and partitioned tables (`relkind` `r` / `p`);
//!   partitions themselves are left out (they belong to their parent);
//! - columns: `format_type` type, NOT NULL, `pg_get_expr` default, comments;
//!   identity columns and serial columns (a `nextval` default on a sequence
//!   owned by the column) are `auto_increment`, and a serial column's
//!   `nextval(...)` default is dropped;
//! - constraints: PRIMARY KEY / UNIQUE / FOREIGN KEY with column order
//!   (`conkey` / `confkey` unnested with ordinality) and CHECK (expression
//!   from `pg_get_expr(conbin, conrelid, true)`, i.e. the pretty-printed
//!   text inside `CHECK (...)`);
//! - indexes not backing a constraint, key columns only (no `INCLUDE`);
//! - views and materialized views (`pg_get_viewdef(oid, true)`, trailing `;`
//!   removed);
//! - sequences not owned by a column (serial / identity sequences are part of
//!   their column);
//! - functions and procedures (`prokind` `f` / `p`, aggregates and window
//!   functions skipped, extension members skipped);
//! - triggers (`NOT tgisinternal`, not on partitions; `pg_get_triggerdef`).
//!
//! Limitations (the model has no place for them): generated columns are
//! reported as plain columns without a default; expression and partial
//! indexes are skipped; index method (gin, gist...), sort order, opclass and
//! collation, FK actions / deferrability, exclusion constraints and
//! `NOT VALID` are not represented. View definitions are rendered by
//! `pg_get_viewdef` relative to the session's `search_path`: objects outside
//! it are schema-qualified.

use rowlens_core::{Connection, DriverKind, Result, Row};
use rowlens_meta::{
    Column, Constraint, ConstraintKind, Index, Partition, PartitionSource, Partitioning, Routine,
    RoutineKind, SchemaObjects, Sequence, Table, Trigger, View,
};

use crate::{
    boolean, find_table, finish_table, int, non_empty, opt_text, query, quote_literal, text,
};

fn lit(s: &str) -> String {
    quote_literal(DriverKind::Postgres, s)
}

/// `AND <col> = '<table>'` when a single table is requested.
fn table_filter(col: &str, table: Option<&str>) -> String {
    table
        .map(|t| format!(" AND {col} = {}", lit(t)))
        .unwrap_or_default()
}

pub(crate) async fn schema(conn: &dyn Connection, schema: &str) -> Result<SchemaObjects> {
    Ok(SchemaObjects {
        schema: schema.to_string(),
        // Tables are the core of a schema: they must be readable.
        tables: tables(conn, schema, None).await?,
        views: optional("views", views(conn, schema).await)?,
        sequences: optional("sequences", sequences(conn, schema).await)?,
        routines: optional("routines", routines(conn, schema).await)?,
        triggers: optional("triggers", triggers(conn, schema).await)?,
        partitions: optional("partitions", partitions(conn, schema).await)?,
    })
}

/// A server that speaks the PostgreSQL protocol without being PostgreSQL
/// (CockroachDB, YugabyteDB...) may lack the catalog function behind one
/// kind of object, such as `pg_get_triggerdef`. That kind is then reported
/// as empty, instead of failing the whole schema. Only the errors that mean
/// "this server does not have that" count; a permission error or a lost
/// connection still fails.
fn optional<T: Default>(what: &str, result: Result<T>) -> Result<T> {
    match result {
        Err(rowlens_core::Error::Query(q))
            if matches!(
                q.code.as_deref(),
                // undefined_function, undefined_table, undefined_column,
                // feature_not_supported
                Some("42883" | "42P01" | "42703" | "0A000")
            ) =>
        {
            tracing::warn!("this server cannot list {what}: {}", q.message);
            Ok(T::default())
        }
        other => other,
    }
}

/// Partitioned tables of `schema` with their partitions. A partition that
/// is partitioned itself carries its key in `partitioned_by` and its own
/// partitions in `children`, to any depth.
/// Row counts are the planner's estimate (`reltuples`, `None` before the
/// first ANALYZE / VACUUM); sizes include indexes and TOAST. A partitioned
/// partition holds no data itself, so its size (and a missing row estimate)
/// is the sum of its partitions.
pub(crate) async fn partitions(
    conn: &dyn Connection,
    schema: &str,
) -> Result<std::collections::BTreeMap<String, Partitioning>> {
    let s = lit(schema);
    let rows = query(
        conn,
        &format!(
            "WITH RECURSIVE tree AS (
                 SELECT p.oid AS root, i.inhparent AS parent, i.inhrelid AS child, 1 AS depth
                 FROM pg_catalog.pg_class p
                 JOIN pg_catalog.pg_namespace n ON n.oid = p.relnamespace
                 LEFT JOIN pg_catalog.pg_inherits i ON i.inhparent = p.oid
                 WHERE n.nspname = {s} AND p.relkind = 'p' AND NOT COALESCE(p.relispartition, false)
                 UNION ALL
                 SELECT t.root, i.inhparent, i.inhrelid, t.depth + 1
                 FROM tree t
                 JOIN pg_catalog.pg_inherits i ON i.inhparent = t.child
             )
             SELECT r.relname, pg_catalog.pg_get_partkeydef(r.oid),
                    cn.nspname, ch.relname,
                    pg_catalog.pg_get_expr(ch.relpartbound, ch.oid),
                    ch.reltuples::bigint, pg_catalog.pg_total_relation_size(ch.oid),
                    CASE WHEN ch.relkind = 'p' THEN pg_catalog.pg_get_partkeydef(ch.oid) END,
                    t.parent::text, t.child::text, (t.parent = t.root)::int
             FROM tree t
             JOIN pg_catalog.pg_class r ON r.oid = t.root
             LEFT JOIN pg_catalog.pg_class ch ON ch.oid = t.child
             LEFT JOIN pg_catalog.pg_namespace cn ON cn.oid = ch.relnamespace
             ORDER BY r.relname, t.depth, cn.nspname, ch.relname"
        ),
    )
    .await?;
    // Per root table: (parent oid, own oid, partition), parents first.
    let mut flat: std::collections::BTreeMap<String, Vec<(String, String, Partition)>> =
        std::collections::BTreeMap::new();
    let mut out = std::collections::BTreeMap::new();
    for r in &rows {
        let root = text(r, 0);
        let def = text(r, 1);
        let (method, key) = split_partkey(&def);
        out.entry(root.clone()).or_insert_with(|| Partitioning {
            source: PartitionSource::Postgres,
            method,
            key,
            subpartition: None,
            partitions: Vec::new(),
        });
        let Some(child) = opt_text(r, 3) else {
            continue; // a partitioned table without partitions yet
        };
        let child_schema = text(r, 2);
        let name = if child_schema == schema {
            child
        } else {
            format!("{child_schema}.{child}")
        };
        let parent = if int(r, 10) == 1 {
            String::new() // a direct partition of the root table
        } else {
            text(r, 8)
        };
        flat.entry(root).or_default().push((
            parent,
            text(r, 9),
            Partition {
                name,
                bound: text(r, 4),
                rows: Some(int(r, 5)).filter(|n| *n >= 0),
                size_bytes: Some(int(r, 6)),
                partitioned_by: opt_text(r, 7),
                children: Vec::new(),
            },
        ));
    }
    for (root, parts) in flat {
        if let Some(p) = out.get_mut(&root) {
            p.partitions = nest_partitions(&parts, "");
        }
    }
    Ok(out)
}

/// The partitions whose parent is `parent` ("" for the root table), each
/// with its own partitions nested and their sizes added up.
fn nest_partitions(flat: &[(String, String, Partition)], parent: &str) -> Vec<Partition> {
    flat.iter()
        .filter(|(p, _, _)| p == parent)
        .map(|(_, oid, part)| {
            let mut part = part.clone();
            part.children = nest_partitions(flat, oid);
            if !part.children.is_empty() {
                let sum = |f: fn(&Partition) -> Option<i64>| {
                    part.children.iter().filter_map(f).sum::<i64>()
                };
                part.size_bytes = Some(part.size_bytes.unwrap_or(0) + sum(|c| c.size_bytes));
                if part.rows.is_none() {
                    part.rows = Some(sum(|c| c.rows));
                }
            }
            part
        })
        .collect()
}

/// `RANGE (created_at)` → (`RANGE`, `created_at`).
fn split_partkey(def: &str) -> (String, String) {
    match def.split_once(" (") {
        Some((method, key)) => (
            method.trim().to_string(),
            key.trim_end().strip_suffix(')').unwrap_or(key).to_string(),
        ),
        None => (def.trim().to_string(), String::new()),
    }
}

const TABLE_KINDS: &str = "c.relkind IN ('r', 'p') AND NOT COALESCE(c.relispartition, false)";

/// `pg_constraint.confdeltype` / `confupdtype` as a referential action.
fn pg_action(code: &str) -> Option<String> {
    let action = match code {
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => return None,
    };
    Some(action.into())
}

pub(crate) async fn tables(
    conn: &dyn Connection,
    schema: &str,
    only: Option<&str>,
) -> Result<Vec<Table>> {
    let s = lit(schema);
    let filter = table_filter("c.relname", only);

    let table_rows = query(
        conn,
        &format!(
            "SELECT c.relname, obj_description(c.oid, 'pg_class')
             FROM pg_catalog.pg_class c
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = {s} AND {TABLE_KINDS}{filter}"
        ),
    )
    .await?;
    let mut tables: Vec<Table> = table_rows
        .iter()
        .map(|r| Table {
            name: text(r, 0),
            columns: Vec::new(),
            indexes: Vec::new(),
            constraints: Vec::new(),
            comment: non_empty(opt_text(r, 1)),
        })
        .collect();
    tables.sort_by(|a, b| a.name.cmp(&b.name));
    if tables.is_empty() {
        return Ok(tables);
    }

    // Columns. `owned_seq`: a sequence depends on the column automatically
    // (serial) or internally (identity).
    let col_rows = query(
        conn,
        &format!(
            "SELECT c.relname, a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod),
                    a.attnotnull, pg_catalog.pg_get_expr(d.adbin, d.adrelid),
                    a.attidentity <> '', a.attgenerated <> '',
                    pg_catalog.col_description(c.oid, a.attnum),
                    EXISTS (SELECT 1 FROM pg_catalog.pg_depend dep
                            JOIN pg_catalog.pg_class sq ON sq.oid = dep.objid AND sq.relkind = 'S'
                            WHERE dep.classid = 'pg_catalog.pg_class'::regclass
                              AND dep.refclassid = 'pg_catalog.pg_class'::regclass
                              AND dep.refobjid = c.oid AND dep.refobjsubid = a.attnum
                              AND dep.deptype IN ('a', 'i'))
             FROM pg_catalog.pg_attribute a
             JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
             WHERE n.nspname = {s} AND {TABLE_KINDS}{filter}
               AND a.attnum > 0 AND NOT a.attisdropped
             ORDER BY c.relname, a.attnum"
        ),
    )
    .await?;
    for r in &col_rows {
        let Some(ix) = find_table(&tables, &text(r, 0)) else {
            continue;
        };
        let identity = boolean(r, 5);
        let generated = boolean(r, 6);
        let owned_seq = boolean(r, 8);
        let mut default = opt_text(r, 4).filter(|_| !generated);
        let serial = owned_seq
            && default
                .as_deref()
                .is_some_and(|d| d.starts_with("nextval("));
        if serial {
            default = None;
        }
        tables[ix].columns.push(Column {
            name: text(r, 1),
            type_name: text(r, 2),
            nullable: !boolean(r, 3),
            default,
            primary_key: false,
            auto_increment: identity || serial,
            comment: non_empty(opt_text(r, 7)),
        });
    }

    // Constraints, one row per key column (one row for a CHECK).
    let con_rows = query(
        conn,
        &format!(
            "SELECT c.relname, con.conname, con.contype, a.attname,
                    fn.nspname, fc.relname, fa.attname,
                    pg_catalog.pg_get_expr(con.conbin, con.conrelid, true),
                    con.confdeltype::text, con.confupdtype::text
             FROM pg_catalog.pg_constraint con
             JOIN pg_catalog.pg_class c ON c.oid = con.conrelid
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             LEFT JOIN LATERAL unnest(
                 CASE WHEN con.contype = 'c' THEN NULL ELSE con.conkey END)
                 WITH ORDINALITY AS k(attnum, ord) ON true
             LEFT JOIN pg_catalog.pg_attribute a
                    ON a.attrelid = con.conrelid AND a.attnum = k.attnum
             LEFT JOIN pg_catalog.pg_class fc ON fc.oid = con.confrelid
             LEFT JOIN pg_catalog.pg_namespace fn ON fn.oid = fc.relnamespace
             LEFT JOIN pg_catalog.pg_attribute fa
                    ON fa.attrelid = con.confrelid AND fa.attnum = con.confkey[k.ord]
             WHERE n.nspname = {s} AND {TABLE_KINDS}{filter}
               AND con.contype IN ('p', 'u', 'f', 'c')
             ORDER BY c.relname, con.conname, k.ord"
        ),
    )
    .await?;
    for r in &con_rows {
        let Some(ix) = find_table(&tables, &text(r, 0)) else {
            continue;
        };
        let name = text(r, 1);
        let contype = text(r, 2);
        let column = opt_text(r, 3);
        let constraints = &mut tables[ix].constraints;
        let existing = constraints.iter_mut().rev().find(|c| c.name == name);
        if let Some(c) = existing {
            match &mut c.kind {
                ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns } => {
                    columns.extend(column);
                }
                ConstraintKind::ForeignKey {
                    columns,
                    ref_columns,
                    ..
                } => {
                    columns.extend(column);
                    ref_columns.extend(opt_text(r, 6));
                }
                ConstraintKind::Check { .. } => {}
            }
            continue;
        }
        let kind = match contype.as_str() {
            "p" => ConstraintKind::PrimaryKey {
                columns: column.into_iter().collect(),
            },
            "u" => ConstraintKind::Unique {
                columns: column.into_iter().collect(),
            },
            "f" => {
                let ref_schema = text(r, 4);
                ConstraintKind::ForeignKey {
                    columns: column.into_iter().collect(),
                    ref_schema: (ref_schema != schema).then_some(ref_schema),
                    ref_table: text(r, 5),
                    ref_columns: opt_text(r, 6).into_iter().collect(),
                    on_delete: pg_action(&text(r, 8)),
                    on_update: pg_action(&text(r, 9)),
                }
            }
            _ => ConstraintKind::Check {
                expression: text(r, 7),
            },
        };
        constraints.push(Constraint { name, kind });
    }

    // Indexes that do not back a constraint. `indnkeyatts` excludes INCLUDE
    // columns; attnum 0 is an expression.
    let idx_rows = query(
        conn,
        &format!(
            "SELECT c.relname, i.relname, ix.indisunique, a.attname,
                    ix.indexprs IS NOT NULL OR ix.indpred IS NOT NULL
             FROM pg_catalog.pg_index ix
             JOIN pg_catalog.pg_class i ON i.oid = ix.indexrelid
             JOIN pg_catalog.pg_class c ON c.oid = ix.indrelid
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             CROSS JOIN LATERAL unnest(ix.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord)
             LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.attnum
             WHERE n.nspname = {s} AND {TABLE_KINDS}{filter}
               AND k.ord <= ix.indnkeyatts
               AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint con
                               WHERE con.conindid = ix.indexrelid
                                 AND con.contype IN ('p', 'u', 'x'))
             ORDER BY c.relname, i.relname, k.ord"
        ),
    )
    .await?;
    let mut skipped: Vec<(usize, String)> = Vec::new();
    for r in &idx_rows {
        let Some(ix) = find_table(&tables, &text(r, 0)) else {
            continue;
        };
        let name = text(r, 1);
        let column = opt_text(r, 3);
        let complex = boolean(r, 4) || column.is_none();
        let indexes = &mut tables[ix].indexes;
        if complex {
            indexes.retain(|i| i.name != name);
            skipped.push((ix, name));
            continue;
        }
        if skipped.iter().any(|(t, n)| *t == ix && *n == name) {
            continue;
        }
        match indexes.iter_mut().find(|i| i.name == name) {
            Some(index) => index.columns.extend(column),
            None => indexes.push(Index {
                name,
                columns: column.into_iter().collect(),
                unique: boolean(r, 2),
            }),
        }
    }

    for t in &mut tables {
        finish_table(t);
    }
    Ok(tables)
}

async fn views(conn: &dyn Connection, schema: &str) -> Result<Vec<View>> {
    let rows = query(
        conn,
        &format!(
            "SELECT c.relname, c.relkind = 'm', pg_catalog.pg_get_viewdef(c.oid, true)
             FROM pg_catalog.pg_class c
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = {} AND c.relkind IN ('v', 'm')",
            lit(schema)
        ),
    )
    .await?;
    let mut views: Vec<View> = rows
        .iter()
        .map(|r| View {
            name: text(r, 0),
            materialized: boolean(r, 1),
            definition: clean_viewdef(&text(r, 2)),
        })
        .collect();
    views.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(views)
}

/// `pg_get_viewdef` output starts with a space and ends with `;`.
fn clean_viewdef(def: &str) -> String {
    def.trim().trim_end_matches(';').trim_end().to_string()
}

async fn sequences(conn: &dyn Connection, schema: &str) -> Result<Vec<Sequence>> {
    let rows = query(
        conn,
        &format!(
            "SELECT c.relname, pg_catalog.format_type(sq.seqtypid, NULL)
             FROM pg_catalog.pg_class c
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             JOIN pg_catalog.pg_sequence sq ON sq.seqrelid = c.oid
             WHERE n.nspname = {} AND c.relkind = 'S'
               AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_depend dep
                               WHERE dep.classid = 'pg_catalog.pg_class'::regclass
                                 AND dep.objid = c.oid
                                 AND dep.refclassid = 'pg_catalog.pg_class'::regclass
                                 AND dep.deptype IN ('a', 'i'))",
            lit(schema)
        ),
    )
    .await?;
    let mut seqs: Vec<Sequence> = rows
        .iter()
        .map(|r| Sequence {
            name: text(r, 0),
            data_type: opt_text(r, 1),
        })
        .collect();
    seqs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(seqs)
}

async fn routines(conn: &dyn Connection, schema: &str) -> Result<Vec<Routine>> {
    let rows = query(
        conn,
        &format!(
            "SELECT p.proname, p.prokind,
                    pg_catalog.pg_get_function_identity_arguments(p.oid),
                    pg_catalog.pg_get_function_result(p.oid),
                    pg_catalog.pg_get_functiondef(p.oid)
             FROM pg_catalog.pg_proc p
             JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace
             WHERE n.nspname = {} AND p.prokind IN ('f', 'p')
               AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_depend dep
                               WHERE dep.classid = 'pg_catalog.pg_proc'::regclass
                                 AND dep.objid = p.oid AND dep.deptype = 'e')",
            lit(schema)
        ),
    )
    .await?;
    let mut routines: Vec<Routine> = rows.iter().map(routine).collect();
    routines.sort_by(|a, b| (&a.name, &a.signature).cmp(&(&b.name, &b.signature)));
    Ok(routines)
}

fn routine(r: &Row) -> Routine {
    let name = text(r, 0);
    let kind = if text(r, 1) == "p" {
        RoutineKind::Procedure
    } else {
        RoutineKind::Function
    };
    let mut signature = format!("{name}({})", text(r, 2));
    if kind == RoutineKind::Function
        && let Some(result) = opt_text(r, 3)
    {
        signature.push_str(&format!(" RETURNS {result}"));
    }
    Routine {
        name,
        kind,
        signature,
        body: text(r, 4).trim_end().to_string(),
    }
}

async fn triggers(conn: &dyn Connection, schema: &str) -> Result<Vec<Trigger>> {
    let rows = query(
        conn,
        &format!(
            "SELECT t.tgname, c.relname, pg_catalog.pg_get_triggerdef(t.oid, true)
             FROM pg_catalog.pg_trigger t
             JOIN pg_catalog.pg_class c ON c.oid = t.tgrelid
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = {} AND NOT t.tgisinternal AND NOT COALESCE(c.relispartition, false)",
            lit(schema)
        ),
    )
    .await?;
    let mut triggers: Vec<Trigger> = rows
        .iter()
        .map(|r| Trigger {
            name: text(r, 0),
            table: text(r, 1),
            definition: text(r, 2),
        })
        .collect();
    triggers.sort_by(|a, b| (&a.table, &a.name).cmp(&(&b.table, &b.name)));
    Ok(triggers)
}

#[cfg(test)]
mod partition_tests {
    use super::split_partkey;

    #[test]
    fn splits_partition_key_definition() {
        assert_eq!(
            split_partkey("RANGE (created_at)"),
            ("RANGE".into(), "created_at".into())
        );
        assert_eq!(
            split_partkey("LIST (lower((region)::text))"),
            ("LIST".into(), "lower((region)::text)".into())
        );
    }
}
