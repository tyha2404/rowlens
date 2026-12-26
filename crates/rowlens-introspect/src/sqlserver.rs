//! SQL Server / Azure SQL introspection through the `sys` catalog views (the
//! schema is a T-SQL schema of the connected database).
//!
//! Covers:
//! - tables (`sys.objects` type `U`) with the `MS_Description` extended
//!   property as comment;
//! - columns: declared type (`nvarchar(50)`, `decimal(18,2)`, …), nullability,
//!   defaults (the definition of the default constraint, already
//!   parenthesised), `IDENTITY`, and the `MS_Description` comment;
//! - constraints: primary key and unique constraints (`sys.indexes`), foreign
//!   keys and check constraints;
//! - indexes: clustered / nonclustered indexes that are not backing a key
//!   (unique ones are marked `unique`); filtered, columnstore, XML and spatial
//!   indexes are skipped, and included columns are dropped;
//! - views, procedures, functions and triggers from `sys.sql_modules`; the
//!   view `definition` is the `SELECT` after `AS`, while routine `body` and
//!   trigger `definition` are the complete `CREATE` statement (empty when the
//!   object is encrypted or the login cannot see its text);
//! - sequences.
//!
//! Limitations: computed columns are reported as plain columns; foreign-key
//! actions, collations, partitioning and table options are not represented.

use rowlens_core::{Connection, DriverKind, Result};
use rowlens_meta::{
    Column, Constraint, ConstraintKind, Index, Routine, RoutineKind, SchemaObjects, Sequence,
    Table, Trigger, View,
};
use rowlens_sql::{Dialect, Lexer, TokenKind};

use crate::{
    boolean, find_table, finish_table, int, non_empty, opt_text, query, quote_literal,
    strip_schema_qualifier, text,
};

fn lit(s: &str) -> String {
    quote_literal(DriverKind::SqlServer, s)
}

fn table_filter(col: &str, table: Option<&str>) -> String {
    table
        .map(|t| format!(" AND {col} = {}", lit(t)))
        .unwrap_or_default()
}

pub(crate) async fn schema(conn: &dyn Connection, schema: &str) -> Result<SchemaObjects> {
    Ok(SchemaObjects {
        schema: schema.to_owned(),
        tables: tables(conn, schema, None).await?,
        views: views(conn, schema).await?,
        sequences: sequences(conn, schema).await?,
        routines: routines(conn, schema).await?,
        triggers: triggers(conn, schema).await?,
        partitions: Default::default(),
    })
}

/// `nvarchar(50)`, `varchar(max)`, `decimal(18,2)`, `datetime2(3)`, `int`.
/// `max_length` is in bytes, as `sys.columns` reports it.
pub(crate) fn sql_type(name: &str, max_length: i64, precision: i64, scale: i64) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "varchar" | "char" | "varbinary" | "binary" => {
            if max_length < 0 {
                format!("{lower}(max)")
            } else {
                format!("{lower}({max_length})")
            }
        }
        "nvarchar" | "nchar" => {
            if max_length < 0 {
                format!("{lower}(max)")
            } else {
                format!("{lower}({})", max_length / 2)
            }
        }
        "decimal" | "numeric" => format!("{lower}({precision},{scale})"),
        "datetime2" | "datetimeoffset" | "time" => format!("{lower}({scale})"),
        _ => name.to_owned(),
    }
}

pub(crate) async fn tables(
    conn: &dyn Connection,
    schema: &str,
    only: Option<&str>,
) -> Result<Vec<Table>> {
    let s = lit(schema);
    let filter = table_filter("o.name", only);

    let table_rows = query(
        conn,
        &format!(
            "SELECT o.name, CAST(ep.value AS nvarchar(max)) \
             FROM sys.objects o \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             LEFT JOIN sys.extended_properties ep ON ep.class = 1 AND ep.major_id = o.object_id \
               AND ep.minor_id = 0 AND ep.name = N'MS_Description' \
             WHERE s.name = {s} AND o.type = 'U' AND o.is_ms_shipped = 0{filter}"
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

    let col_rows = query(
        conn,
        &format!(
            "SELECT o.name, c.name, ty.name, c.max_length, c.precision, c.scale, \
                    c.is_nullable, dc.definition, c.is_identity, CAST(ep.value AS nvarchar(max)) \
             FROM sys.columns c \
             JOIN sys.objects o ON o.object_id = c.object_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             JOIN sys.types ty ON ty.user_type_id = c.user_type_id \
             LEFT JOIN sys.default_constraints dc ON dc.object_id = c.default_object_id \
             LEFT JOIN sys.extended_properties ep ON ep.class = 1 AND ep.major_id = c.object_id \
               AND ep.minor_id = c.column_id AND ep.name = N'MS_Description' \
             WHERE s.name = {s} AND o.type = 'U' AND o.is_ms_shipped = 0{filter} \
             ORDER BY o.name, c.column_id"
        ),
    )
    .await?;
    for r in &col_rows {
        let Some(ix) = find_table(&tables, &text(r, 0)) else {
            continue;
        };
        tables[ix].columns.push(Column {
            name: text(r, 1),
            type_name: sql_type(&text(r, 2), int(r, 3), int(r, 4), int(r, 5)),
            nullable: boolean(r, 6),
            default: non_empty(opt_text(r, 7)),
            primary_key: false,
            auto_increment: boolean(r, 8),
            comment: non_empty(opt_text(r, 9)),
        });
    }

    // Primary key and unique constraints: one row per key column.
    let key_rows = query(
        conn,
        &format!(
            "SELECT o.name, i.name, i.is_primary_key, c.name \
             FROM sys.indexes i \
             JOIN sys.objects o ON o.object_id = i.object_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE s.name = {s} AND o.type = 'U' AND o.is_ms_shipped = 0{filter} \
               AND (i.is_primary_key = 1 OR i.is_unique_constraint = 1) \
               AND ic.is_included_column = 0 \
             ORDER BY o.name, i.name, ic.key_ordinal"
        ),
    )
    .await?;
    for r in &key_rows {
        let Some(ix) = find_table(&tables, &text(r, 0)) else {
            continue;
        };
        let (name, primary, column) = (text(r, 1), boolean(r, 2), text(r, 3));
        let constraints = &mut tables[ix].constraints;
        let existing = constraints.iter_mut().find(|c| {
            c.name == name
                && matches!(
                    c.kind,
                    ConstraintKind::PrimaryKey { .. } | ConstraintKind::Unique { .. }
                )
        });
        match existing.map(|c| &mut c.kind) {
            Some(ConstraintKind::PrimaryKey { columns } | ConstraintKind::Unique { columns }) => {
                columns.push(column);
            }
            _ => constraints.push(Constraint {
                name,
                kind: if primary {
                    ConstraintKind::PrimaryKey {
                        columns: vec![column],
                    }
                } else {
                    ConstraintKind::Unique {
                        columns: vec![column],
                    }
                },
            }),
        }
    }

    let fk_rows = query(
        conn,
        &format!(
            "SELECT po.name, fk.name, pc.name, rs.name, ro.name, rc.name, \
             fk.delete_referential_action_desc, fk.update_referential_action_desc \
             FROM sys.foreign_key_columns fkc \
             JOIN sys.foreign_keys fk ON fk.object_id = fkc.constraint_object_id \
             JOIN sys.objects po ON po.object_id = fkc.parent_object_id \
             JOIN sys.schemas ps ON ps.schema_id = po.schema_id \
             JOIN sys.columns pc ON pc.object_id = fkc.parent_object_id \
               AND pc.column_id = fkc.parent_column_id \
             JOIN sys.objects ro ON ro.object_id = fkc.referenced_object_id \
             JOIN sys.schemas rs ON rs.schema_id = ro.schema_id \
             JOIN sys.columns rc ON rc.object_id = fkc.referenced_object_id \
               AND rc.column_id = fkc.referenced_column_id \
             WHERE ps.name = {s}{} \
             ORDER BY po.name, fk.name, fkc.constraint_column_id",
            table_filter("po.name", only)
        ),
    )
    .await?;
    for r in &fk_rows {
        let Some(ix) = find_table(&tables, &text(r, 0)) else {
            continue;
        };
        let name = text(r, 1);
        let constraints = &mut tables[ix].constraints;
        let existing = constraints
            .iter_mut()
            .find(|c| c.name == name && matches!(c.kind, ConstraintKind::ForeignKey { .. }));
        match existing.map(|c| &mut c.kind) {
            Some(ConstraintKind::ForeignKey {
                columns,
                ref_columns,
                ..
            }) => {
                columns.push(text(r, 2));
                ref_columns.push(text(r, 5));
            }
            _ => {
                let ref_schema = text(r, 3);
                constraints.push(Constraint {
                    name,
                    kind: ConstraintKind::ForeignKey {
                        columns: vec![text(r, 2)],
                        ref_schema: (ref_schema != schema).then_some(ref_schema),
                        ref_table: text(r, 4),
                        ref_columns: vec![text(r, 5)],
                        on_delete: rowlens_meta::fk_action(&text(r, 6)),
                        on_update: rowlens_meta::fk_action(&text(r, 7)),
                    },
                });
            }
        }
    }

    let check_rows = query(
        conn,
        &format!(
            "SELECT o.name, cc.name, cc.definition \
             FROM sys.check_constraints cc \
             JOIN sys.objects o ON o.object_id = cc.parent_object_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             WHERE s.name = {s} AND o.type = 'U'{filter}"
        ),
    )
    .await?;
    for r in &check_rows {
        if let Some(ix) = find_table(&tables, &text(r, 0)) {
            tables[ix].constraints.push(Constraint {
                name: text(r, 1),
                kind: ConstraintKind::Check {
                    expression: text(r, 2),
                },
            });
        }
    }

    // Indexes that are not keys: clustered (1) and nonclustered (2) only.
    let idx_rows = query(
        conn,
        &format!(
            "SELECT o.name, i.name, i.is_unique, c.name \
             FROM sys.indexes i \
             JOIN sys.objects o ON o.object_id = i.object_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE s.name = {s} AND o.type = 'U' AND o.is_ms_shipped = 0{filter} \
               AND i.is_primary_key = 0 AND i.is_unique_constraint = 0 \
               AND i.type IN (1, 2) AND i.has_filter = 0 \
               AND ic.is_included_column = 0 AND ic.key_ordinal > 0 \
             ORDER BY o.name, i.name, ic.key_ordinal"
        ),
    )
    .await?;
    for r in &idx_rows {
        let Some(ix) = find_table(&tables, &text(r, 0)) else {
            continue;
        };
        let (name, column) = (text(r, 1), text(r, 3));
        let indexes = &mut tables[ix].indexes;
        match indexes.iter_mut().find(|i| i.name == name) {
            Some(index) => index.columns.push(column),
            None => indexes.push(Index {
                name,
                columns: vec![column],
                unique: boolean(r, 2),
            }),
        }
    }

    for t in &mut tables {
        finish_table(t);
    }
    Ok(tables)
}

/// The `SELECT` of `CREATE VIEW name [(cols)] [WITH …] AS <select>`.
pub(crate) fn view_body(definition: &str) -> String {
    let as_at = Lexer::new(definition, Dialect::SqlServer)
        .find(|t| t.kind == TokenKind::Word && t.text(definition).eq_ignore_ascii_case("as"))
        .map(|t| t.range.end);
    match as_at {
        Some(end) => definition[end..].trim().to_owned(),
        None => definition.trim().to_owned(),
    }
}

async fn views(conn: &dyn Connection, schema: &str) -> Result<Vec<View>> {
    let rows = query(
        conn,
        &format!(
            "SELECT o.name, m.definition FROM sys.objects o \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             JOIN sys.sql_modules m ON m.object_id = o.object_id \
             WHERE s.name = {} AND o.type = 'V' AND o.is_ms_shipped = 0",
            lit(schema)
        ),
    )
    .await?;
    let mut views: Vec<View> = rows
        .iter()
        .map(|r| View {
            name: text(r, 0),
            materialized: false,
            definition: strip_schema_qualifier(&view_body(&text(r, 1)), schema, Dialect::SqlServer),
        })
        .collect();
    views.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(views)
}

async fn sequences(conn: &dyn Connection, schema: &str) -> Result<Vec<Sequence>> {
    let rows = query(
        conn,
        &format!(
            "SELECT q.name, ty.name FROM sys.sequences q \
             JOIN sys.schemas s ON s.schema_id = q.schema_id \
             JOIN sys.types ty ON ty.user_type_id = q.user_type_id \
             WHERE s.name = {}",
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
    let s = lit(schema);
    let rows = query(
        conn,
        &format!(
            "SELECT o.name, o.type, m.definition FROM sys.objects o \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             JOIN sys.sql_modules m ON m.object_id = o.object_id \
             WHERE s.name = {s} AND o.type IN ('P', 'FN', 'IF', 'TF') AND o.is_ms_shipped = 0"
        ),
    )
    .await?;
    let param_rows = query(
        conn,
        &format!(
            "SELECT o.name, p.name, p.parameter_id, ty.name, p.max_length, p.precision, p.scale, \
                    p.is_output \
             FROM sys.parameters p \
             JOIN sys.objects o ON o.object_id = p.object_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             JOIN sys.types ty ON ty.user_type_id = p.user_type_id \
             WHERE s.name = {s} AND o.type IN ('P', 'FN', 'IF', 'TF') AND o.is_ms_shipped = 0 \
             ORDER BY o.name, p.parameter_id"
        ),
    )
    .await?;

    let mut routines: Vec<Routine> = rows
        .iter()
        .map(|r| {
            let name = text(r, 0);
            let function = text(r, 1).trim() != "P";
            let mut args = Vec::new();
            let mut returns = None;
            for p in param_rows.iter().filter(|p| text(p, 0) == name) {
                let ty = sql_type(&text(p, 3), int(p, 4), int(p, 5), int(p, 6));
                if int(p, 2) == 0 {
                    returns = Some(ty);
                } else {
                    let out = if boolean(p, 7) { " OUTPUT" } else { "" };
                    args.push(format!("{} {ty}{out}", text(p, 1)));
                }
            }
            let mut signature = format!("{name}({})", args.join(", "));
            if function && let Some(ty) = returns {
                signature.push_str(&format!(" RETURNS {ty}"));
            }
            Routine {
                name,
                kind: if function {
                    RoutineKind::Function
                } else {
                    RoutineKind::Procedure
                },
                signature,
                body: strip_schema_qualifier(&text(r, 2), schema, Dialect::SqlServer),
            }
        })
        .collect();
    routines.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(routines)
}

async fn triggers(conn: &dyn Connection, schema: &str) -> Result<Vec<Trigger>> {
    let rows = query(
        conn,
        &format!(
            "SELECT tr.name, o.name, m.definition FROM sys.triggers tr \
             JOIN sys.objects o ON o.object_id = tr.parent_id \
             JOIN sys.schemas s ON s.schema_id = o.schema_id \
             JOIN sys.sql_modules m ON m.object_id = tr.object_id \
             WHERE s.name = {} AND tr.parent_class = 1",
            lit(schema)
        ),
    )
    .await?;
    let mut triggers: Vec<Trigger> = rows
        .iter()
        .map(|r| Trigger {
            name: text(r, 0),
            table: text(r, 1),
            definition: strip_schema_qualifier(&text(r, 2), schema, Dialect::SqlServer),
        })
        .collect();
    triggers.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(triggers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_written_as_declared() {
        assert_eq!(sql_type("nvarchar", 100, 0, 0), "nvarchar(50)");
        assert_eq!(sql_type("nvarchar", -1, 0, 0), "nvarchar(max)");
        assert_eq!(sql_type("varchar", 20, 0, 0), "varchar(20)");
        assert_eq!(sql_type("decimal", 9, 18, 2), "decimal(18,2)");
        assert_eq!(sql_type("datetime2", 8, 27, 3), "datetime2(3)");
        assert_eq!(sql_type("int", 4, 10, 0), "int");
    }

    #[test]
    fn a_view_is_reduced_to_its_select() {
        assert_eq!(
            view_body("CREATE VIEW [dbo].[v] AS\nSELECT 1 AS a"),
            "SELECT 1 AS a"
        );
        assert_eq!(
            view_body("create view v (a, b) with schemabinding as select x, y from t"),
            "select x, y from t"
        );
        // An `AS` inside the select is not the separator.
        assert_eq!(
            view_body("CREATE VIEW v AS SELECT a AS b FROM t"),
            "SELECT a AS b FROM t"
        );
    }
}
