//! Table designer tool tab: create a table or change an existing one.
//!
//! The form (columns, indexes, foreign keys, unique and check constraints)
//! is turned into a [`TableSpec`], then into a `rowlens_meta::Table`; the
//! live SQL preview is `generate_table_ddl` for a new table and `diff_table`
//! (the `ALTER`s from the introspected table) for an existing one. Apply
//! runs those statements in one transaction where DDL is transactional
//! (PostgreSQL, SQLite) and one by one on MySQL.

use crate::pick;
use crate::pointer::PointerExt as _;
use std::collections::HashSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_config::SavedTool;
use rowlens_core::DriverKind;
use rowlens_meta::{
    Column, Constraint, ConstraintKind, Index, SqliteExtras, Table, diff_table_renamed,
    finish_sqlite_rebuild, generate_table_ddl, rename_in_expression,
};
use rowlens_sql::Dialect;

use crate::objects::{
    SQLITE_REBUILD_MARKER, ddl_schema, refresh_schema, run_ddl, statements, transactional_ddl,
};
use crate::tools::{ToolContext, ToolEvent, dialect_of};
use crate::workspace::Workspace;

// ----- model --------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnSpec {
    /// The column's name in the table being edited; `None` for a new column.
    /// A different `name` is a rename, which keeps the column's data.
    pub origin: Option<String>,
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub default: String,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub comment: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexSpec {
    pub name: String,
    /// Comma-separated column names.
    pub columns: String,
    pub unique: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForeignKeySpec {
    pub name: String,
    pub columns: String,
    /// `table` or `schema.table`.
    pub ref_table: String,
    pub ref_columns: String,
    /// Referential actions (`CASCADE`, `SET NULL`…); empty is `NO ACTION`.
    pub on_delete: String,
    pub on_update: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UniqueSpec {
    pub name: String,
    pub columns: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckSpec {
    pub name: String,
    pub expression: String,
}

/// What the designer form holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableSpec {
    pub name: String,
    pub comment: String,
    pub columns: Vec<ColumnSpec>,
    pub indexes: Vec<IndexSpec>,
    pub foreign_keys: Vec<ForeignKeySpec>,
    pub uniques: Vec<UniqueSpec>,
    pub checks: Vec<CheckSpec>,
}

fn list(cols: &str) -> Vec<String> {
    cols.split(',')
        .map(|c| c.trim().to_owned())
        .filter(|c| !c.is_empty())
        .collect()
}

fn opt(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

impl TableSpec {
    /// The form for an existing table.
    pub fn from_table(t: &Table) -> Self {
        let mut spec = TableSpec {
            name: t.name.clone(),
            comment: t.comment.clone().unwrap_or_default(),
            columns: t
                .columns
                .iter()
                .map(|c| ColumnSpec {
                    origin: Some(c.name.clone()),
                    name: c.name.clone(),
                    type_name: c.type_name.clone(),
                    nullable: c.nullable,
                    default: c.default.clone().unwrap_or_default(),
                    primary_key: c.primary_key,
                    auto_increment: c.auto_increment,
                    comment: c.comment.clone().unwrap_or_default(),
                })
                .collect(),
            indexes: t
                .indexes
                .iter()
                .map(|i| IndexSpec {
                    name: i.name.clone(),
                    columns: i.columns.join(", "),
                    unique: i.unique,
                })
                .collect(),
            ..Default::default()
        };
        let pk = rowlens_meta::primary_key_columns(t);
        for col in &mut spec.columns {
            col.primary_key = pk.contains(&col.name);
        }
        for c in &t.constraints {
            match &c.kind {
                ConstraintKind::PrimaryKey { .. } => {}
                ConstraintKind::Unique { columns } => spec.uniques.push(UniqueSpec {
                    name: c.name.clone(),
                    columns: columns.join(", "),
                }),
                ConstraintKind::ForeignKey {
                    columns,
                    ref_schema,
                    ref_table,
                    ref_columns,
                    on_delete,
                    on_update,
                } => spec.foreign_keys.push(ForeignKeySpec {
                    name: c.name.clone(),
                    columns: columns.join(", "),
                    ref_table: match ref_schema {
                        Some(s) => format!("{s}.{ref_table}"),
                        None => ref_table.clone(),
                    },
                    ref_columns: ref_columns.join(", "),
                    on_delete: on_delete.clone().unwrap_or_default(),
                    on_update: on_update.clone().unwrap_or_default(),
                }),
                ConstraintKind::Check { expression } => spec.checks.push(CheckSpec {
                    name: c.name.clone(),
                    expression: expression.clone(),
                }),
            }
        }
        spec
    }

    /// `(old name, new name)` of the renamed columns.
    pub fn renames(&self) -> Vec<(String, String)> {
        self.columns
            .iter()
            .filter_map(|c| {
                let (from, to) = (c.origin.as_deref()?, c.name.trim());
                (!to.is_empty() && from != to).then(|| (from.to_owned(), to.to_owned()))
            })
            .collect()
    }

    /// Columns of `original` this form no longer has: their data goes.
    pub fn dropped_columns(&self, original: &Table) -> Vec<String> {
        original
            .columns
            .iter()
            .filter(|o| {
                !self.columns.iter().any(|c| {
                    let used = !(c.name.trim().is_empty() && c.type_name.trim().is_empty());
                    used && match &c.origin {
                        Some(origin) => *origin == o.name,
                        // Removed and added again under the same name: the
                        // diff keeps that column.
                        None => c.name.trim() == o.name,
                    }
                })
            })
            .map(|c| c.name.clone())
            .collect()
    }

    /// The table this form describes. `original` (the table being edited)
    /// keeps the primary key's name and key order when its columns did not
    /// change. Rows left completely empty are ignored.
    pub fn to_table(&self, original: Option<&Table>) -> Result<Table, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("The table needs a name.".into());
        }
        let mut columns = Vec::new();
        let mut seen = HashSet::new();
        for (i, c) in self.columns.iter().enumerate() {
            let cname = c.name.trim();
            let ctype = c.type_name.trim();
            if cname.is_empty() && ctype.is_empty() {
                continue;
            }
            if cname.is_empty() {
                return Err(format!("Column {} needs a name.", i + 1));
            }
            if ctype.is_empty() {
                return Err(format!("Column {cname} needs a type."));
            }
            if !seen.insert(cname.to_owned()) {
                return Err(format!("Column {cname} appears twice."));
            }
            columns.push(Column {
                name: cname.to_owned(),
                type_name: ctype.to_owned(),
                nullable: c.nullable && !c.primary_key,
                default: opt(&c.default),
                primary_key: c.primary_key,
                auto_increment: c.auto_increment,
                comment: opt(&c.comment),
            });
        }
        if columns.is_empty() {
            return Err("Add at least one column.".into());
        }
        // Indexes and keys may still use the old name of a renamed column.
        let renames = self.renames();
        let follow = |cols: Vec<String>| -> Vec<String> {
            cols.into_iter()
                .map(|c| match renames.iter().find(|(from, _)| *from == c) {
                    Some((_, to)) if !seen.contains(&c) => to.clone(),
                    _ => c,
                })
                .collect()
        };
        let known = |cols: &[String], what: &str| -> Result<(), String> {
            if cols.is_empty() {
                return Err(format!("{what} needs at least one column."));
            }
            match cols.iter().find(|c| !seen.contains(c.as_str())) {
                Some(c) => Err(format!("{what}: there is no column {c}.")),
                None => Ok(()),
            }
        };

        let mut constraints = Vec::new();
        let pk: Vec<String> = columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| c.name.clone())
            .collect();
        if !pk.is_empty() {
            let old = original.and_then(|t| {
                t.constraints.iter().find_map(|c| match &c.kind {
                    ConstraintKind::PrimaryKey { columns } => {
                        Some((c.name.clone(), follow(columns.clone())))
                    }
                    _ => None,
                })
            });
            let same_set =
                |cols: &Vec<String>| cols.len() == pk.len() && cols.iter().all(|c| pk.contains(c));
            let (pk_name, pk_cols) = match old {
                Some((n, cols)) if same_set(&cols) => (n, cols),
                Some((n, _)) => (n, pk),
                None => (String::new(), pk),
            };
            constraints.push(Constraint {
                name: pk_name,
                kind: ConstraintKind::PrimaryKey { columns: pk_cols },
            });
        }
        for u in &self.uniques {
            if u.name.trim().is_empty() && u.columns.trim().is_empty() {
                continue;
            }
            let cols = follow(list(&u.columns));
            known(&cols, "Unique constraint")?;
            constraints.push(Constraint {
                name: u.name.trim().to_owned(),
                kind: ConstraintKind::Unique { columns: cols },
            });
        }
        for fk in &self.foreign_keys {
            if [&fk.name, &fk.columns, &fk.ref_table, &fk.ref_columns]
                .iter()
                .all(|s| s.trim().is_empty())
            {
                continue;
            }
            let cols = follow(list(&fk.columns));
            known(&cols, "Foreign key")?;
            let target = fk.ref_table.trim();
            if target.is_empty() {
                return Err("A foreign key needs a target table.".into());
            }
            let (ref_schema, ref_table) = match target.split_once('.') {
                Some((s, t)) => (Some(s.trim().to_owned()), t.trim().to_owned()),
                None => (None, target.to_owned()),
            };
            let mut ref_columns = list(&fk.ref_columns);
            if original.is_some_and(|t| t.name == ref_table) && ref_schema.is_none() {
                ref_columns = follow(ref_columns);
            }
            if !ref_columns.is_empty() && ref_columns.len() != cols.len() {
                return Err(format!(
                    "Foreign key to {target}: {} column(s) reference {} column(s).",
                    cols.len(),
                    ref_columns.len()
                ));
            }
            constraints.push(Constraint {
                name: fk.name.trim().to_owned(),
                kind: ConstraintKind::ForeignKey {
                    columns: cols,
                    ref_schema,
                    ref_table,
                    ref_columns,
                    on_delete: rowlens_meta::fk_action(&fk.on_delete),
                    on_update: rowlens_meta::fk_action(&fk.on_update),
                },
            });
        }
        for ch in &self.checks {
            if ch.name.trim().is_empty() && ch.expression.trim().is_empty() {
                continue;
            }
            let expression = ch.expression.trim();
            if expression.is_empty() {
                return Err("A check constraint needs an expression.".into());
            }
            constraints.push(Constraint {
                name: ch.name.trim().to_owned(),
                kind: ConstraintKind::Check {
                    expression: expression.to_owned(),
                },
            });
        }

        let mut indexes = Vec::new();
        for ix in &self.indexes {
            if ix.name.trim().is_empty() && ix.columns.trim().is_empty() {
                continue;
            }
            let cols = follow(list(&ix.columns));
            known(&cols, "Index")?;
            let iname = match ix.name.trim() {
                "" => format!("{name}_{}_idx", cols.join("_")),
                n => n.to_owned(),
            };
            indexes.push(Index {
                name: iname,
                columns: cols,
                unique: ix.unique,
            });
        }

        Ok(Table {
            name: name.to_owned(),
            columns,
            indexes,
            constraints,
            comment: opt(&self.comment),
        })
    }
}

/// The statements that create (`original` = `None`) or alter the table.
/// `extras` is what SQLite needs to rebuild the table without losses.
pub fn preview_statements(
    driver: DriverKind,
    schema: &str,
    original: Option<&Table>,
    spec: &TableSpec,
    extras: &SqliteExtras,
) -> Result<Vec<String>, String> {
    let mut table = spec.to_table(original)?;
    let dialect = dialect_of(driver);
    let schema = ddl_schema(driver, schema);
    let Some(old) = original else {
        return Ok(vec![generate_table_ddl(dialect, schema, &table)]);
    };
    let renames = spec.renames();
    // Checks may still use the old name of a renamed column.
    let gone: Vec<(String, String)> = renames
        .iter()
        .filter(|(from, _)| !table.columns.iter().any(|c| c.name == *from))
        .cloned()
        .collect();
    if !gone.is_empty() {
        for c in &mut table.constraints {
            if let ConstraintKind::Check { expression } = &mut c.kind {
                *expression = rename_in_expression(dialect, expression, &gone);
            }
        }
    }
    let stmts = diff_table_renamed(dialect, schema, old, &table, &renames);
    if driver != DriverKind::Sqlite {
        return Ok(stmts);
    }
    finish_sqlite_rebuild(stmts, schema, old, &table, !renames.is_empty(), extras)
}

/// Why applying `stmts` deserves a confirmation, one line each.
pub fn apply_warnings(
    original: Option<&Table>,
    spec: &TableSpec,
    stmts: &[String],
    production: Option<&str>,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(name) = production {
        out.push(format!("• This changes {name}, a PRODUCTION database."));
    }
    if let Some(old) = original {
        let dropped = spec.dropped_columns(old);
        if !dropped.is_empty() {
            out.push(format!(
                "• Deletes {} and all the data in {}: {}.",
                crate::results::plural(dropped.len(), "column"),
                if dropped.len() == 1 { "it" } else { "them" },
                dropped.join(", ")
            ));
        }
        let converted: Vec<&str> = spec
            .columns
            .iter()
            .filter(|c| {
                old.columns.iter().any(|o| {
                    c.origin.as_deref() == Some(o.name.as_str())
                        && !c.type_name.trim().eq_ignore_ascii_case(o.type_name.trim())
                })
            })
            .map(|c| c.name.trim())
            .collect();
        if !converted.is_empty() {
            out.push(format!(
                "• Changes the type of {}: values may be converted, shortened or rejected.",
                converted.join(", ")
            ));
        }
        if stmts.iter().any(|s| s.contains(SQLITE_REBUILD_MARKER)) && !out.is_empty() {
            out.push("• SQLite copies the rows into a new table that replaces this one.".into());
        }
    }
    out
}

// ----- opening ------------------------------------------------------------------

/// Open the designer on `table` of `schema`, or on a new table.
pub fn open_designer(
    ws: &mut Workspace,
    database: Option<String>,
    schema: String,
    table: Option<String>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(ctx) = ws.tool_context() else {
        window.push_notification(Notification::warning("Connect to a database first."), cx);
        return;
    };
    let (key, title) = match &table {
        Some(t) => (
            format!(
                "designer\u{1f}{}\u{1f}{schema}\u{1f}{t}",
                database.as_deref().unwrap_or_default()
            ),
            format!("Design: {t}"),
        ),
        None => {
            let n = NEW_TABLES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            (format!("designer-new-{n}"), "New table".to_owned())
        }
    };
    let tool = SavedTool {
        database: database.clone(),
        schema: Some(schema.clone()),
        object: table.clone(),
        // A new table has nothing to come back to: it is not restored.
        ..SavedTool::new(if table.is_some() { "designer" } else { "" }, key, title)
    };
    ws.open_tool(tool, window, cx, move |window, cx| {
        cx.new(|cx| TableDesigner::new(ctx, database, schema, table, window, cx))
    });
}

static NEW_TABLES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

/// Tools menu: a new table in the current schema.
#[expect(dead_code)]
pub fn open_new_table(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(ctx) = ws.tool_context() else {
        window.push_notification(Notification::warning("Connect to a database first."), cx);
        return;
    };
    let meta = ctx.databases.read(cx).default_metadata();
    let catalog = meta.read(cx).catalog();
    let schema = catalog
        .default_schema
        .clone()
        .or_else(|| catalog.schemas.first().map(|s| s.name.clone()))
        .unwrap_or_default();
    open_designer(ws, None, schema, None, window, cx);
}

// ----- view ---------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Columns,
    Indexes,
    ForeignKeys,
    Uniques,
    Checks,
}

impl Section {
    const ALL: [Section; 5] = [
        Section::Columns,
        Section::Indexes,
        Section::ForeignKeys,
        Section::Uniques,
        Section::Checks,
    ];

    /// Text inputs: placeholder and width (`None` = takes the rest).
    fn inputs(self) -> &'static [(&'static str, Option<f32>)] {
        match self {
            Section::Columns => &[
                ("name", Some(150.)),
                ("type", Some(170.)),
                ("default", Some(170.)),
                ("comment", None),
            ],
            Section::Indexes => &[("name (optional)", Some(200.)), ("columns: a, b", None)],
            Section::ForeignKeys => &[
                ("name (optional)", Some(160.)),
                ("columns: a, b", Some(150.)),
                ("target table", Some(160.)),
                ("target columns", None),
                ("on delete", Some(120.)),
                ("on update", Some(120.)),
            ],
            Section::Uniques => &[("name (optional)", Some(200.)), ("columns: a, b", None)],
            Section::Checks => &[("name (optional)", Some(200.)), ("expression", None)],
        }
    }

    fn singular(self) -> &'static str {
        match self {
            Section::Columns => "column",
            Section::Indexes => "index",
            Section::ForeignKeys => "foreign key",
            Section::Uniques => "unique constraint",
            Section::Checks => "check constraint",
        }
    }

    fn tab(self) -> &'static str {
        match self {
            Section::Columns => "Columns",
            Section::Indexes => "Indexes",
            Section::ForeignKeys => "Foreign keys",
            Section::Uniques => "Unique",
            Section::Checks => "Checks",
        }
    }

    fn flags(self) -> &'static [&'static str] {
        match self {
            Section::Columns => &["Nullable", "PK", "Auto-inc"],
            Section::Indexes => &["Unique"],
            _ => &[],
        }
    }
}

/// Referential actions `dialect` has.
fn fk_actions(dialect: Dialect) -> pick::Source {
    const NONE: (&str, &str) = ("", "NO ACTION");
    const CASCADE: (&str, &str) = ("CASCADE", "CASCADE");
    const SET_NULL: (&str, &str) = ("SET NULL", "SET NULL");
    const SET_DEFAULT: (&str, &str) = ("SET DEFAULT", "SET DEFAULT");
    const RESTRICT: (&str, &str) = ("RESTRICT", "RESTRICT");
    pick::labeled(match dialect {
        // InnoDB refuses SET DEFAULT, and RESTRICT is its NO ACTION.
        Dialect::MySql => &[NONE, CASCADE, SET_NULL],
        Dialect::SqlServer => &[NONE, CASCADE, SET_NULL, SET_DEFAULT],
        _ => &[NONE, CASCADE, SET_NULL, SET_DEFAULT, RESTRICT],
    })
}

struct Row {
    /// Columns: the name in the table being edited (see [`ColumnSpec::origin`]).
    origin: Option<String>,
    inputs: Vec<Entity<InputState>>,
    flags: Vec<bool>,
    _subscriptions: Vec<Subscription>,
}

impl Row {
    fn text(&self, i: usize, cx: &App) -> String {
        self.inputs[i].read(cx).value().to_string()
    }
}

pub struct TableDesigner {
    ctx: ToolContext,
    /// The plan holds statements nobody applied yet.
    dirty: bool,
    database: Option<String>,
    schema: String,
    /// The table as introspected (editing), `None` for a new table.
    original: Option<Table>,
    /// SQLite: triggers, indexes and options a rebuild has to put back.
    extras: SqliteExtras,
    /// Name of the table being loaded.
    loading: Option<String>,
    name: Entity<InputState>,
    comment: Entity<InputState>,
    rows: Vec<(Section, Vec<Row>)>,
    /// The section shown in the form.
    active: Section,
    preview: Entity<EditorState>,
    /// Statements the preview shows (what Apply runs).
    planned: Result<Vec<String>, String>,
    applying: bool,
    message: Option<(bool, String)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ToolEvent> for TableDesigner {}

impl TableDesigner {
    pub fn new(
        ctx: ToolContext,
        database: Option<String>,
        schema: String,
        table: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("table name"));
        let comment = cx.new(|cx| InputState::new(window, cx).placeholder("table comment"));
        let preview = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(true)
                .soft_wrap(false)
                .language("sql")
        });
        let subscriptions = vec![
            cx.subscribe_in(&name, window, Self::on_input),
            cx.subscribe_in(&comment, window, Self::on_input),
        ];
        let mut this = Self {
            ctx,
            database,
            schema,
            original: None,
            extras: SqliteExtras::default(),
            loading: table.clone(),
            name,
            comment,
            rows: Section::ALL.iter().map(|s| (*s, Vec::new())).collect(),
            active: Section::Columns,
            preview,
            planned: Ok(Vec::new()),
            applying: false,
            dirty: false,
            message: None,
            _subscriptions: subscriptions,
        };
        match table {
            Some(t) => this.load(t, window, cx),
            None => {
                let pk_type = match this.ctx.kind() {
                    DriverKind::Postgres => "bigint",
                    DriverKind::MySql => "BIGINT",
                    DriverKind::Sqlite => "INTEGER",
                    DriverKind::SqlServer => "bigint",
                    // Not reachable: the designer is not offered for these.
                    DriverKind::MongoDb | DriverKind::Redis => "",
                };
                this.add_row(
                    Section::Columns,
                    &["id", pk_type, "", ""],
                    &[false, true, true],
                    window,
                    cx,
                );
                this.add_row(Section::Columns, &[], &[], window, cx);
                this.update_preview(window, cx);
                let name = this.name.clone();
                window.defer(cx, move |window, cx| {
                    name.update(cx, |i, cx| i.focus(window, cx))
                });
            }
        }
        this
    }

    fn on_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let InputEvent::Change = event {
            self.update_preview(window, cx);
        }
    }

    /// Read the table again from the server and reset the form.
    fn load(&mut self, table: String, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = Some(table.clone());
        self.message = None;
        cx.notify();
        let (ctx, database, schema) =
            (self.ctx.clone(), self.database.clone(), self.schema.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = crate::runtime::run(async move {
                let conn = ctx.open(database).await?;
                let found =
                    rowlens_introspect::introspect_table(conn.as_ref(), &schema, &table).await?;
                let extras = rowlens_introspect::sqlite_extras(conn.as_ref(), &schema)
                    .await?
                    .remove(&table)
                    .unwrap_or_default();
                Ok(found.map(|t| (t, extras)))
            })
            .await;
            this.update_in(cx, |this, window, cx| {
                let name = this.loading.take().unwrap_or_default();
                match result {
                    Ok(Some((t, extras))) => {
                        this.extras = extras;
                        this.set_table(t, window, cx)
                    }
                    Ok(None) => this.message = Some((false, format!("Table {name} not found."))),
                    Err(e) => this.message = Some((false, format!("Cannot read {name}: {e}"))),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_table(&mut self, table: Table, window: &mut Window, cx: &mut Context<Self>) {
        let spec = TableSpec::from_table(&table);
        self.original = Some(table);
        self.name
            .update(cx, |i, cx| i.set_value(spec.name.clone(), window, cx));
        self.comment
            .update(cx, |i, cx| i.set_value(spec.comment.clone(), window, cx));
        for (_, rows) in &mut self.rows {
            rows.clear();
        }
        for c in &spec.columns {
            self.add_row(
                Section::Columns,
                &[&c.name, &c.type_name, &c.default, &c.comment],
                &[c.nullable, c.primary_key, c.auto_increment],
                window,
                cx,
            );
            if let Some(row) = self.rows_mut(Section::Columns).last_mut() {
                row.origin = c.origin.clone();
            }
        }
        for i in &spec.indexes {
            self.add_row(
                Section::Indexes,
                &[&i.name, &i.columns],
                &[i.unique],
                window,
                cx,
            );
        }
        for f in &spec.foreign_keys {
            self.add_row(
                Section::ForeignKeys,
                &[
                    &f.name,
                    &f.columns,
                    &f.ref_table,
                    &f.ref_columns,
                    &f.on_delete,
                    &f.on_update,
                ],
                &[],
                window,
                cx,
            );
        }
        for u in &spec.uniques {
            self.add_row(Section::Uniques, &[&u.name, &u.columns], &[], window, cx);
        }
        for c in &spec.checks {
            self.add_row(Section::Checks, &[&c.name, &c.expression], &[], window, cx);
        }
        self.update_preview(window, cx);
    }

    fn rows_mut(&mut self, section: Section) -> &mut Vec<Row> {
        &mut self
            .rows
            .iter_mut()
            .find(|(s, _)| *s == section)
            .expect("every section has rows")
            .1
    }

    fn rows(&self, section: Section) -> &[Row] {
        &self
            .rows
            .iter()
            .find(|(s, _)| *s == section)
            .expect("every section has rows")
            .1
    }

    fn add_row(
        &mut self,
        section: Section,
        values: &[&str],
        flags: &[bool],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut inputs = Vec::new();
        let mut subscriptions = Vec::new();
        for (i, (placeholder, _)) in section.inputs().iter().enumerate() {
            let value = values.get(i).copied().unwrap_or_default().to_owned();
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(*placeholder)
                    .default_value(value)
            });
            subscriptions.push(cx.subscribe_in(&input, window, Self::on_input));
            inputs.push(input);
        }
        let flags = (0..section.flags().len())
            .map(|i| {
                flags
                    .get(i)
                    .copied()
                    .unwrap_or(section == Section::Columns && i == 0)
            })
            .collect();
        self.rows_mut(section).push(Row {
            origin: None,
            inputs,
            flags,
            _subscriptions: subscriptions,
        });
    }

    fn spec(&self, cx: &App) -> TableSpec {
        let text = |s: Section| -> Vec<Vec<String>> {
            self.rows(s)
                .iter()
                .map(|r| (0..r.inputs.len()).map(|i| r.text(i, cx)).collect())
                .collect()
        };
        let flags = |s: Section| -> Vec<Vec<bool>> {
            self.rows(s).iter().map(|r| r.flags.clone()).collect()
        };
        TableSpec {
            name: self.name.read(cx).value().to_string(),
            comment: self.comment.read(cx).value().to_string(),
            columns: text(Section::Columns)
                .into_iter()
                .zip(flags(Section::Columns))
                .zip(self.rows(Section::Columns))
                .map(|((t, f), row)| ColumnSpec {
                    origin: row.origin.clone(),
                    name: t[0].clone(),
                    type_name: t[1].clone(),
                    default: t[2].clone(),
                    comment: t[3].clone(),
                    nullable: f[0],
                    primary_key: f[1],
                    auto_increment: f[2],
                })
                .collect(),
            indexes: text(Section::Indexes)
                .into_iter()
                .zip(flags(Section::Indexes))
                .map(|(t, f)| IndexSpec {
                    name: t[0].clone(),
                    columns: t[1].clone(),
                    unique: f[0],
                })
                .collect(),
            foreign_keys: text(Section::ForeignKeys)
                .into_iter()
                .map(|t| ForeignKeySpec {
                    name: t[0].clone(),
                    columns: t[1].clone(),
                    ref_table: t[2].clone(),
                    ref_columns: t[3].clone(),
                    on_delete: t[4].clone(),
                    on_update: t[5].clone(),
                })
                .collect(),
            uniques: text(Section::Uniques)
                .into_iter()
                .map(|t| UniqueSpec {
                    name: t[0].clone(),
                    columns: t[1].clone(),
                })
                .collect(),
            checks: text(Section::Checks)
                .into_iter()
                .map(|t| CheckSpec {
                    name: t[0].clone(),
                    expression: t[1].clone(),
                })
                .collect(),
        }
    }

    fn dialect(&self) -> Dialect {
        dialect_of(self.ctx.kind())
    }

    fn update_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            return;
        }
        let spec = self.spec(cx);
        self.planned = preview_statements(
            self.ctx.kind(),
            &self.schema,
            self.original.as_ref(),
            &spec,
            &self.extras,
        );
        let text = match &self.planned {
            Ok(stmts) if stmts.is_empty() => "-- No changes.".to_owned(),
            Ok(stmts) => {
                let mut text = stmts.join("\n");
                if !transactional_ddl(self.ctx.kind()) {
                    text = format!(
                        "-- MySQL commits each DDL statement: they run one by one, without a transaction.\n{text}"
                    );
                }
                text
            }
            Err(e) => format!("-- {e}"),
        };
        self.preview
            .update(cx, |e, cx| e.set_value(text, window, cx));
        let dirty = matches!(&self.planned, Ok(stmts) if !stmts.is_empty());
        if dirty != self.dirty {
            self.dirty = dirty;
            cx.emit(ToolEvent::DirtyChanged(dirty));
        }
        // "Applied." is about the last run, not about these new changes.
        if !matches!(&self.planned, Ok(stmts) if stmts.is_empty())
            && matches!(self.message, Some((true, _)))
        {
            self.message = None;
        }
        cx.notify();
    }

    /// Run the preview, after asking when it deletes data or the connection
    /// is Production.
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(planned) = self.planned.clone() else {
            return;
        };
        if self.applying || self.loading.is_some() {
            return;
        }
        let stmts = statements(&planned, self.dialect());
        if stmts.is_empty() {
            self.message = Some((
                false,
                "Nothing to run: this change has to be made by hand, see the notes in the SQL \
                 preview."
                    .into(),
            ));
            cx.notify();
            return;
        }
        let source = &self.ctx.source;
        let production = (source.environment == rowlens_core::Environment::Production)
            .then(|| source.display_name());
        let warnings = apply_warnings(
            self.original.as_ref(),
            &self.spec(cx),
            &stmts,
            production.as_deref(),
        );
        if warnings.is_empty() {
            return self.run_apply(stmts, window, cx);
        }
        let title = match &self.original {
            Some(t) => format!("Change table {}?", t.name),
            None => "Create this table?".to_owned(),
        };
        let this = cx.entity().downgrade();
        crate::data_tools::confirm_write(
            window,
            cx,
            title.into(),
            warnings.join("\n"),
            "Apply",
            move |window, cx| {
                let stmts = stmts.clone();
                this.update(cx, |this, cx| this.run_apply(stmts, window, cx))
                    .ok();
            },
        );
    }

    fn run_apply(&mut self, stmts: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        let new_name = self.name.read(cx).value().trim().to_owned();
        self.applying = true;
        self.message = None;
        cx.notify();
        let (ctx, database) = (self.ctx.clone(), self.database.clone());
        cx.spawn_in(window, async move |this, cx| {
            let open = ctx.clone();
            let db = database.clone();
            let result = crate::runtime::run(async move {
                let conn = open.open(db).await?;
                Ok(run_ddl(conn, stmts).await)
            })
            .await;
            this.update_in(cx, |this, window, cx| {
                this.applying = false;
                let transactional = transactional_ddl(this.ctx.kind());
                match result {
                    Ok(Ok(())) => {
                        refresh_schema(&this.ctx, this.database.as_deref(), &this.schema, cx);
                        window.push_notification(
                            Notification::success(format!("Table {new_name} saved")),
                            cx,
                        );
                        cx.emit(ToolEvent::TitleChanged(
                            format!("Design: {new_name}").into(),
                        ));
                        this.load(new_name.clone(), window, cx);
                        // After `load`, which clears the previous message.
                        this.message = Some((true, "Applied.".into()));
                    }
                    Ok(Err(failure)) => {
                        let (stmt, e) = *failure;
                        let what = if transactional {
                            "Nothing was changed (rolled back)."
                        } else {
                            "Statements before it were applied."
                        };
                        this.message = Some((false, format!("{e}\nin: {stmt}\n{what}")));
                        if !transactional {
                            refresh_schema(&this.ctx, this.database.as_deref(), &this.schema, cx);
                        }
                    }
                    Err(e) => this.message = Some((false, e.to_string())),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove_row(
        &mut self,
        section: Section,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows_mut(section);
        if ix < rows.len() {
            rows.remove(ix);
        }
        self.update_preview(window, cx);
    }

    fn move_row(&mut self, ix: usize, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows_mut(Section::Columns);
        let other = if up { ix.checked_sub(1) } else { Some(ix + 1) };
        if let Some(other) = other.filter(|o| *o < rows.len()) {
            rows.swap(ix, other);
            self.update_preview(window, cx);
        }
    }

    fn render_section(&self, section: Section, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let border = theme.border;
        let head_bg = theme.muted.opacity(0.5);
        let theme_warning = theme.warning;
        let s_ix = Section::ALL.iter().position(|s| *s == section).unwrap_or(0);
        let actions_w = if section == Section::Columns {
            84.
        } else {
            28.
        };
        let no_comments = section == Section::Columns && self.ctx.kind() == DriverKind::Sqlite;
        let header = h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .font_semibold()
            .text_color(muted)
            .bg(head_bg)
            .border_b_1()
            .border_color(border)
            .child(div().w(px(20.)).child("#"))
            .children(
                section
                    .inputs()
                    .iter()
                    .enumerate()
                    .map(|(i_ix, (label, width))| {
                        let label = label.split(" (").next().unwrap_or(label).to_owned();
                        // SQLite stores no comments: no column for them.
                        let label = if no_comments && i_ix == 3 {
                            String::new()
                        } else {
                            label
                        };
                        match width {
                            Some(w) => div().w(px(*w)).child(label),
                            None => div().flex_1().child(label),
                        }
                    }),
            )
            .children(section.flags().iter().map(|f| {
                div()
                    .w(px(64.))
                    .flex()
                    .justify_center()
                    .child(f.to_string())
            }))
            .child(div().w(px(actions_w)));
        let dialect = self.dialect();
        let n_rows = self.rows(section).len();
        let rows = self.rows(section).iter().enumerate().map(|(r_ix, row)| {
            let id = s_ix * 10_000 + r_ix;
            let is_pk = section == Section::Columns && row.flags.get(1).copied().unwrap_or(false);
            h_flex()
                .gap_2()
                .px_2()
                .py_1()
                .when(r_ix + 1 < n_rows, |this| {
                    this.border_b_1().border_color(border)
                })
                .hover(|this| this.bg(head_bg.opacity(0.4)))
                .child(
                    div()
                        .w(px(20.))
                        .text_xs()
                        .text_color(muted)
                        .child(if is_pk {
                            Icon::new(crate::icons::KEY)
                                .xsmall()
                                .text_color(theme_warning)
                                .into_any_element()
                        } else {
                            (r_ix + 1).to_string().into_any_element()
                        }),
                )
                .children(row.inputs.iter().zip(section.inputs()).enumerate().map(
                    |(i_ix, (input, (_, width)))| {
                        let field = Input::new(input).small();
                        let cell = match width {
                            Some(w) => div().w(px(*w)),
                            None => div().flex_1().min_w_0(),
                        };
                        // Column type: a real dropdown (nothing to type); the
                        // default and the rest are plain text boxes.
                        if no_comments && i_ix == 3 {
                            div().flex_1()
                        } else if section == Section::Columns && i_ix == 1 {
                            pick::dropdown(
                                ("designer-pick", id * 10 + i_ix),
                                input,
                                width.unwrap_or(170.),
                                "Pick a type",
                                pick::column_types(dialect),
                                cx,
                            )
                        } else if section == Section::ForeignKeys && i_ix >= 4 {
                            pick::dropdown_empty(
                                ("designer-pick", id * 10 + i_ix),
                                input,
                                width.unwrap_or(120.),
                                "What happens to the rows that reference a deleted or changed key",
                                fk_actions(dialect),
                                "NO ACTION",
                                cx,
                            )
                        } else {
                            cell.child(field)
                        }
                    },
                ))
                .children(row.flags.iter().enumerate().map(|(f_ix, checked)| {
                    let checked = *checked;
                    div().w(px(64.)).flex().justify_center().child(
                        Checkbox::new(("designer-flag", id * 10 + f_ix))
                            .cursor_pointer()
                            .small()
                            .checked(checked)
                            .on_click(cx.listener(move |this, value: &bool, window, cx| {
                                if let Some(row) = this.rows_mut(section).get_mut(r_ix) {
                                    row.flags[f_ix] = *value;
                                    // A key column is never NULL.
                                    if section == Section::Columns && f_ix == 1 && *value {
                                        row.flags[0] = false;
                                    }
                                }
                                this.update_preview(window, cx);
                            })),
                    )
                }))
                .child(
                    h_flex()
                        .w(px(actions_w))
                        .justify_end()
                        .when(section == Section::Columns, |this| {
                            this.child(
                                Button::new(("designer-up", id))
                                    .cursor_pointer()
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::ArrowUp)
                                    .tooltip("Move up")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.move_row(r_ix, true, window, cx)
                                    })),
                            )
                            .child(
                                Button::new(("designer-down", id))
                                    .cursor_pointer()
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::ArrowDown)
                                    .tooltip("Move down")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.move_row(r_ix, false, window, cx)
                                    })),
                            )
                        })
                        .child(
                            Button::new(("designer-remove", id))
                                .cursor_pointer()
                                .xsmall()
                                .ghost()
                                .icon(IconName::Trash)
                                .tooltip("Remove")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_row(section, r_ix, window, cx)
                                })),
                        ),
                )
        });
        v_flex()
            .gap_2()
            .child(
                h_flex().gap_2().child(
                    Button::new(("designer-add", s_ix))
                        .cursor_pointer()
                        .small()
                        .icon(IconName::Plus)
                        .label(format!("Add {}", section.singular()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.add_row(section, &[], &[], window, cx);
                            if let Some(input) =
                                this.rows(section).last().map(|r| r.inputs[0].clone())
                            {
                                window.defer(cx, move |window, cx| {
                                    input.update(cx, |i, cx| i.focus(window, cx))
                                });
                            }
                            this.update_preview(window, cx);
                        })),
                ),
            )
            .child(if n_rows == 0 {
                div()
                    .p_4()
                    .border_1()
                    .border_color(border)
                    .rounded(cx.theme().radius)
                    .text_sm()
                    .text_color(muted)
                    .child(format!(
                        "No {}s yet. Press Add {} to create the first one.",
                        section.singular(),
                        section.singular()
                    ))
                    .into_any_element()
            } else {
                v_flex()
                    .border_1()
                    .border_color(border)
                    .rounded(cx.theme().radius)
                    .overflow_hidden()
                    .child(header)
                    .children(rows)
                    .into_any_element()
            })
    }
}

impl Render for TableDesigner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let editing = self.original.is_some();
        let read_only = self.ctx.source.read_only;
        let can_apply = !read_only
            && !self.applying
            && self.loading.is_none()
            && self.planned.as_ref().is_ok_and(|s| !s.is_empty());
        let target = match ddl_schema(self.ctx.kind(), &self.schema) {
            Some(s) => format!("in {s}"),
            None => String::new(),
        };
        let active = self.active;
        let tabs = h_flex().gap_1().children(Section::ALL.iter().map(|sec| {
            let sec = *sec;
            let n = self.rows(sec).len();
            Button::new(("designer-tab", sec as usize))
                .cursor_pointer()
                .small()
                .ghost()
                .selected(sec == active)
                .label(if n > 0 {
                    format!("{} ({n})", sec.tab())
                } else {
                    sec.tab().to_owned()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active = sec;
                    cx.notify();
                }))
        }));
        let section_view = self.render_section(active, cx).into_any_element();
        v_flex()
            .size_full()
            .bg(theme.background)
            .child(
                h_flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().child(if editing {
                        "Edit table"
                    } else {
                        "New table"
                    }))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(target),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Name"),
                    )
                    .child(div().w(px(220.)).child(Input::new(&self.name).small()))
                    .map(|this| {
                        if self.ctx.kind() == DriverKind::Sqlite {
                            // SQLite keeps no table comments.
                            return this.child(div().flex_1());
                        }
                        this.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Comment"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.comment).small()),
                        )
                    })
                    .when(editing, |this| {
                        this.child(
                            Button::new("designer-reload")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .icon(IconName::RefreshCw)
                                .tooltip("Discard changes and read the table again")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(t) = this.original.as_ref().map(|t| t.name.clone())
                                    {
                                        this.load(t, window, cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        Button::new("designer-apply")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(IconName::Play)
                            .label(if self.applying {
                                "Applying…"
                            } else {
                                "Apply"
                            })
                            .tooltip(if read_only {
                                "The connection is read-only"
                            } else {
                                "Run the SQL preview"
                            })
                            .disabled(!can_apply)
                            .pointer_if(can_apply)
                            .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))),
                    ),
            )
            .when_some(self.loading.clone(), |this, t| {
                this.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("Reading {t}…")),
                )
            })
            .when_some(self.message.clone(), |this, (ok, msg)| {
                this.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_sm()
                        .text_color(if ok { theme.success } else { theme.danger })
                        .child(msg),
                )
            })
            .child(
                div()
                    .id("designer-form")
                    .flex_1()
                    // In a small window the columns keep room; the preview shrinks.
                    .min_h(px(150.))
                    .overflow_y_scroll()
                    .child(v_flex().gap_3().p_3().child(tabs).child(section_view)),
            )
            .child(
                v_flex()
                    .h(px(220.))
                    .flex_shrink(1.)
                    .min_h(px(96.))
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .px_3()
                            .py_1()
                            .gap_2()
                            .child(div().text_sm().font_semibold().child("SQL preview"))
                            .child(div().flex_1())
                            .child(
                                Button::new("designer-copy")
                                    .cursor_pointer()
                                    .small()
                                    .ghost()
                                    .icon(IconName::Copy)
                                    .label("Copy")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let text = this.preview.read(cx).value().to_string();
                                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    })),
                            )
                            .child(
                                Button::new("designer-console")
                                    .cursor_pointer()
                                    .small()
                                    .ghost()
                                    .icon(IconName::SquareTerminal)
                                    .label("Open in console")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let sql = this.preview.read(cx).value().to_string();
                                        cx.emit(ToolEvent::OpenInConsole {
                                            title: Some("Table DDL".into()),
                                            sql,
                                            run: false,
                                            target: Some(crate::tools::ConsoleTarget {
                                                conn_id: None,
                                                database: this.database.clone(),
                                            }),
                                        });
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .px_2()
                            .pb_2()
                            .child(Editor::new(&self.preview).readonly(true).h_full()),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CheckSpec, ColumnSpec, ConstraintKind, DriverKind, ForeignKeySpec, IndexSpec, SqliteExtras,
        TableSpec, apply_warnings, preview_statements,
    };

    fn col(name: &str, ty: &str) -> ColumnSpec {
        ColumnSpec {
            name: name.into(),
            type_name: ty.into(),
            nullable: true,
            ..Default::default()
        }
    }

    fn spec() -> TableSpec {
        TableSpec {
            name: "orders".into(),
            comment: "Customer orders".into(),
            columns: vec![
                ColumnSpec {
                    primary_key: true,
                    auto_increment: true,
                    nullable: true, // ignored: key columns are NOT NULL
                    ..col("id", "bigint")
                },
                ColumnSpec {
                    nullable: false,
                    default: "0".into(),
                    comment: "in cents".into(),
                    ..col("total", "integer")
                },
                col("customer_id", "bigint"),
                ColumnSpec::default(), // empty row: ignored
            ],
            indexes: vec![IndexSpec {
                name: String::new(),
                columns: "customer_id".into(),
                unique: false,
            }],
            foreign_keys: vec![ForeignKeySpec {
                name: "orders_customer_fk".into(),
                columns: "customer_id".into(),
                ref_table: "customers".into(),
                ref_columns: "id".into(),
                ..Default::default()
            }],
            uniques: vec![],
            checks: vec![CheckSpec {
                name: "orders_total_check".into(),
                expression: "total >= 0".into(),
            }],
        }
    }

    #[test]
    fn new_table_sql() {
        let sql = preview_statements(
            DriverKind::Postgres,
            "public",
            None,
            &spec(),
            &SqliteExtras::default(),
        )
        .unwrap();
        assert_eq!(sql.len(), 1);
        let sql = &sql[0];
        assert!(sql.contains("CREATE TABLE \"public\".\"orders\""), "{sql}");
        assert!(
            sql.contains("\"id\" bigint NOT NULL GENERATED BY DEFAULT AS IDENTITY"),
            "{sql}"
        );
        assert!(
            sql.contains("\"total\" integer NOT NULL DEFAULT 0"),
            "{sql}"
        );
        assert!(sql.contains("PRIMARY KEY (\"id\")"), "{sql}");
        assert!(sql.contains(
            "CONSTRAINT \"orders_customer_fk\" FOREIGN KEY (\"customer_id\") REFERENCES \"public\".\"customers\" (\"id\")"
        ), "{sql}");
        assert!(sql.contains("CHECK (total >= 0)"), "{sql}");
        assert!(sql.contains(
            "CREATE INDEX \"orders_customer_id_idx\" ON \"public\".\"orders\" (\"customer_id\");"
        ), "{sql}");
        assert!(sql.contains("COMMENT ON COLUMN \"public\".\"orders\".\"total\" IS 'in cents';"));

        let my = preview_statements(
            DriverKind::MySql,
            "shop",
            None,
            &spec(),
            &SqliteExtras::default(),
        )
        .unwrap();
        assert!(
            my[0].contains("`id` bigint NOT NULL AUTO_INCREMENT"),
            "{}",
            my[0]
        );
        assert!(my[0].contains("COMMENT = 'Customer orders'"));

        let lite = preview_statements(
            DriverKind::Sqlite,
            "main",
            None,
            &spec(),
            &SqliteExtras::default(),
        )
        .unwrap();
        assert!(lite[0].contains("CREATE TABLE \"orders\""), "{}", lite[0]);
        assert!(
            lite[0].contains("\"id\" INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT"),
            "{}",
            lite[0]
        );
    }

    #[test]
    fn edit_round_trip_has_no_changes_then_alters() {
        let original = spec().to_table(None).unwrap();
        let mut s = TableSpec::from_table(&original);
        assert!(
            preview_statements(
                DriverKind::Postgres,
                "public",
                Some(&original),
                &s,
                &SqliteExtras::default()
            )
            .unwrap()
            .is_empty()
        );
        s.columns.push(col("note", "text"));
        s.columns[1].default = "1".into();
        s.indexes.clear();
        let sql = preview_statements(
            DriverKind::Postgres,
            "public",
            Some(&original),
            &s,
            &SqliteExtras::default(),
        )
        .unwrap();
        let all = sql.join("\n");
        assert!(all.contains("ADD COLUMN \"note\" text"), "{all}");
        assert!(
            all.contains("ALTER COLUMN \"total\" SET DEFAULT 1"),
            "{all}"
        );
        assert!(
            all.contains("DROP INDEX \"public\".\"orders_customer_id_idx\""),
            "{all}"
        );
    }

    #[test]
    fn primary_key_name_and_order_are_kept() {
        let mut original = spec().to_table(None).unwrap();
        original.constraints[0].name = "orders_pk".into();
        let s = TableSpec::from_table(&original);
        let t = s.to_table(Some(&original)).unwrap();
        assert_eq!(t.constraints[0].name, "orders_pk");
    }

    #[test]
    fn sqlite_rebuild_keeps_triggers() {
        let original = spec().to_table(None).unwrap();
        let trigger = "CREATE TRIGGER t AFTER INSERT ON orders BEGIN SELECT 1; END".to_owned();
        let partial = "CREATE INDEX part ON orders(total) WHERE total > 0".to_owned();
        let mut extras = SqliteExtras {
            triggers: vec![trigger],
            indexes: vec![("part".into(), partial)],
            unsupported: vec![],
        };
        let preview = |s: &TableSpec, e: &SqliteExtras| {
            preview_statements(DriverKind::Sqlite, "main", Some(&original), s, e)
        };
        let mut s = TableSpec::from_table(&original);
        s.columns[1].type_name = "bigint".into();
        let out = preview(&s, &extras).unwrap();
        let at = |start: &str| out.iter().position(|x| x.contains(start)).unwrap();
        assert!(at("RENAME TO") < at("CREATE INDEX part"));
        assert!(at("CREATE INDEX part") < at("CREATE TRIGGER"));
        assert!(at("CREATE TRIGGER") < at("PRAGMA foreign_keys = ON"));

        // In-place changes keep triggers: nothing added.
        let mut s2 = TableSpec::from_table(&original);
        s2.columns.push(col("x", "text"));
        let out = preview(&s2, &extras).unwrap();
        assert!(!out.iter().any(|x| x.contains("TRIGGER")), "{out:?}");

        // What cannot be carried over stops the rebuild, not other changes.
        extras.unsupported = vec!["generated columns".into()];
        assert!(preview(&s, &extras).unwrap_err().contains("generated"));
        assert!(preview(&s2, &extras).is_ok());
    }

    #[test]
    fn renaming_a_column_keeps_its_data() {
        let original = spec().to_table(None).unwrap();
        let mut s = TableSpec::from_table(&original);
        s.columns[1].name = "amount".into();
        s.columns[2].name = "client_id".into();
        for (kind, schema) in [
            (DriverKind::Postgres, "public"),
            (DriverKind::MySql, "shop"),
            (DriverKind::Sqlite, "main"),
            (DriverKind::SqlServer, "dbo"),
        ] {
            let sql = preview_statements(kind, schema, Some(&original), &s, &Default::default())
                .unwrap()
                .join("\n");
            assert!(!sql.contains("DROP COLUMN"), "{kind}: {sql}");
            assert!(!sql.contains("ADD COLUMN"), "{kind}: {sql}");
            // The index and the foreign key follow without being touched.
            assert!(!sql.contains("INDEX"), "{kind}: {sql}");
            assert!(!sql.contains("FOREIGN KEY"), "{kind}: {sql}");
        }
        assert!(s.dropped_columns(&original).is_empty());
        assert!(apply_warnings(Some(&original), &s, &[], None).is_empty());
    }

    #[test]
    fn destructive_and_production_changes_are_confirmed() {
        let original = spec().to_table(None).unwrap();
        let mut s = TableSpec::from_table(&original);
        s.columns.push(col("note", "text"));
        assert!(apply_warnings(Some(&original), &s, &[], None).is_empty());
        assert_eq!(
            apply_warnings(Some(&original), &s, &[], Some("shop")).len(),
            1
        );
        s.columns[2].type_name = "integer".into();
        s.columns.remove(1);
        let w = apply_warnings(Some(&original), &s, &[], None);
        assert!(w[0].contains("total"), "{w:?}");
        assert!(w[1].contains("customer_id"), "{w:?}");
        // A new table deletes nothing.
        assert!(apply_warnings(None, &spec(), &[], None).is_empty());
    }

    #[test]
    fn validation_errors() {
        let mut s = spec();
        s.name = " ".into();
        assert_eq!(s.to_table(None).unwrap_err(), "The table needs a name.");
        let mut s = spec();
        s.columns.push(col("total", "int"));
        assert_eq!(s.to_table(None).unwrap_err(), "Column total appears twice.");
        let mut s = spec();
        s.columns[2].type_name.clear();
        assert_eq!(
            s.to_table(None).unwrap_err(),
            "Column customer_id needs a type."
        );
        let mut s = spec();
        s.indexes[0].columns = "nope".into();
        assert_eq!(
            s.to_table(None).unwrap_err(),
            "Index: there is no column nope."
        );
        let mut s = spec();
        s.foreign_keys[0].ref_columns = "a, b".into();
        assert!(
            s.to_table(None)
                .unwrap_err()
                .contains("1 column(s) reference 2")
        );
        let mut s = spec();
        s.columns.clear();
        assert_eq!(s.to_table(None).unwrap_err(), "Add at least one column.");
    }

    #[test]
    fn foreign_key_to_other_schema() {
        let mut s = spec();
        s.foreign_keys[0].ref_table = "crm.customers".into();
        let t = s.to_table(None).unwrap();
        let fk = t
            .constraints
            .iter()
            .find_map(|c| match &c.kind {
                ConstraintKind::ForeignKey {
                    ref_schema,
                    ref_table,
                    ..
                } => Some((ref_schema.clone(), ref_table.clone())),
                _ => None,
            })
            .unwrap();
        assert_eq!(fk, (Some("crm".into()), "customers".into()));
    }
}

#[cfg(test)]
mod ui_tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, TestAppContext};
    use rowlens_core::ConnectionConfig;

    use super::TableDesigner;
    use crate::test_support::ToolBench;

    /// The designer on `t (id, name, note)`, with column `note` removed.
    fn drop_note(
        cx: &mut TestAppContext,
        setup: impl FnOnce(&mut ConnectionConfig),
    ) -> ToolBench<TableDesigner> {
        let bench = ToolBench::open(
            cx,
            &[
                "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, note TEXT)",
                "INSERT INTO t VALUES (1, 'a', 'keep me')",
            ],
            setup,
            |ctx, window, cx| {
                TableDesigner::new(ctx, None, "main".into(), Some("t".into()), window, cx)
            },
        );
        bench.wait(cx, "the table", |d| d.original.is_some());
        // Columns are the first section; `note` is the third of them.
        bench.click(cx, ("designer-remove", 2usize));
        bench
    }

    const NOTE: &str = "SELECT COUNT(*) FROM pragma_table_info('t') WHERE name = 'note'";

    /// SCH-05: Apply asks before it deletes a column.
    #[gpui_kit::test]
    fn dropping_a_column_is_confirmed(cx: &mut TestAppContext) {
        let bench = drop_note(cx, |_| {});
        bench.click(cx, "designer-apply");
        assert!(bench.asks(cx));
        bench.click(cx, "cancel");
        assert_eq!(bench.value(NOTE), "1");

        bench.click(cx, "designer-apply");
        bench.click(cx, "ok");
        // The table is read again once the change is applied.
        bench.wait(cx, "the new table", |d| {
            d.original.as_ref().is_some_and(|t| t.columns.len() == 2)
        });
        assert_eq!(bench.value(NOTE), "0");
        assert_eq!(bench.value("SELECT name FROM t"), "a", "the rows stay");

        // The result stays on screen until the next change.
        let message =
            |cx: &mut TestAppContext| cx.read_entity(&bench.view, |d, _| d.message.clone());
        assert_eq!(message(cx), Some((true, "Applied.".into())));
        bench.click(cx, ("designer-remove", 1usize));
        assert_eq!(message(cx), None);
    }

    /// SAFE-05: Apply is off on a read-only connection.
    #[gpui_kit::test]
    fn apply_is_off_on_a_read_only_connection(cx: &mut TestAppContext) {
        let bench = drop_note(cx, |c| c.read_only = true);
        cx.update_window(bench.window.into(), |_, window, _| {
            assert_eq!(window.find("designer-apply").disabled(), Some(true));
        })
        .unwrap();
        bench.click(cx, "designer-apply");
        assert!(!bench.asks(cx));
        assert_eq!(bench.value(NOTE), "1");
    }
}
