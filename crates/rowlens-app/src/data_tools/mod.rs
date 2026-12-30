//! Data tools (S10 / S12): Schema Compare, Data Compare, Import wizard and
//! Data Transfer tool tabs.

#[cfg(test)]
mod compare_db_tests;
mod data_compare;
mod endpoint;
mod export;
mod import;
mod logic;
mod multi;
pub(crate) mod presets;
mod schema_compare;
mod sql_diff;
mod transfer;

pub use logic::group_digits;

use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::*;
use rowlens_config::SavedTool;
use rowlens_core::{Connection, QueryEvent, Row};

use crate::tools::ToolContext;
use crate::workspace::Workspace;

/// Ask before a data tool writes to a Production connection (other
/// environments run `on_ok` straight away).
pub(crate) fn confirm_production(
    window: &mut Window,
    cx: &mut App,
    production: bool,
    description: String,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
) {
    if !production {
        // Deferred: callers are inside their own panel's update, and `on_ok`
        // updates that panel again (calling it now would panic).
        return window.defer(cx, move |window, cx| on_ok(window, cx));
    }
    confirm_write(
        window,
        cx,
        "Write to PRODUCTION?".into(),
        description,
        "Run",
        on_ok,
    );
}

/// Ask before something that changes or deletes data.
pub(crate) fn confirm_write(
    window: &mut Window,
    cx: &mut App,
    title: SharedString,
    description: String,
    ok: &'static str,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_ok = std::rc::Rc::new(on_ok);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let on_ok = on_ok.clone();
        alert
            .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
            .title(title.clone())
            .description(description.clone())
            .show_cancel(true)
            .ok_text(ok)
            .on_ok(move |_, window, cx| {
                on_ok(window, cx);
                true
            })
    });
}

/// Run one statement, returning its rows.
pub(crate) async fn query(conn: &dyn Connection, sql: &str) -> rowlens_core::Result<Vec<Row>> {
    let mut stream = conn.execute(sql, 1000).await?;
    let mut rows = Vec::new();
    while let Some(event) = stream.next().await {
        if let QueryEvent::Rows(batch) = event? {
            rows.extend(batch);
        }
    }
    Ok(rows)
}

/// Run `statements` in order; inside one transaction where DDL is
/// transactional (PostgreSQL, SQLite, SQL Server), rolled back on the first
/// error. Returns how many statements ran.
pub(crate) async fn run_script(
    conn: Arc<dyn Connection>,
    statements: Vec<String>,
) -> rowlens_core::Result<usize> {
    let kind = conn.kind();
    let all = statements.clone();
    let count = statements.len();
    match crate::objects::run_ddl(conn, statements).await {
        Ok(()) => Ok(count),
        Err(failure) => {
            let (stmt, e) = *failure;
            let what = if crate::objects::transactional_ddl(kind) {
                "rolled back"
            } else {
                "stopped (MySQL DDL is not transactional; earlier statements stay applied)"
            };
            let at = match all.iter().position(|s| *s == stmt) {
                Some(i) => format!("statement {} of {count} failed", i + 1),
                None => "a statement failed".to_owned(),
            };
            Err(rowlens_core::Error::Config(format!(
                "{at}, {what}: {e}\n{stmt}"
            )))
        }
    }
}

/// Read a non-empty trimmed path from a text input field.
pub(crate) fn input_path(
    input: &Entity<gpui_kit::component::input::InputState>,
    cx: &App,
) -> Option<std::path::PathBuf> {
    let text = input.read(cx).value().trim().to_string();
    (!text.is_empty()).then(|| std::path::PathBuf::from(text))
}

impl Workspace {
    fn data_tool_context(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ToolContext> {
        let ctx = self.tool_context();
        if ctx.is_none() {
            window.push_notification(Notification::warning("Connect to a database first."), cx);
        }
        ctx
    }

    pub fn open_schema_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ctx) = self.data_tool_context(window, cx) else {
            return;
        };
        self.open_tool(
            SavedTool::new("schema-compare", "schema-compare", "Schema Compare"),
            window,
            cx,
            move |window, cx| cx.new(|cx| schema_compare::SchemaComparePanel::new(ctx, window, cx)),
        );
    }

    pub fn open_data_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ctx) = self.data_tool_context(window, cx) else {
            return;
        };
        self.open_tool(
            SavedTool::new("data-compare", "data-compare", "Data Compare"),
            window,
            cx,
            move |window, cx| cx.new(|cx| data_compare::DataComparePanel::new(ctx, window, cx)),
        );
    }

    /// SQL Diff needs no connection: it compares console texts.
    pub fn open_sql_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.entity().downgrade();
        let consoles = self.console_sources(cx);
        self.open_global_tool(
            SavedTool::new("sql-diff", "sql-diff", "SQL Diff"),
            window,
            cx,
            move |window, cx| {
                cx.new(|cx| sql_diff::SqlDiffPanel::new(workspace, consoles, window, cx))
            },
        );
    }

    pub fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ctx) = self.data_tool_context(window, cx) else {
            return;
        };
        self.open_tool(
            SavedTool::new("import", "import", "Import Data"),
            window,
            cx,
            move |window, cx| cx.new(|cx| import::ImportPanel::new(ctx, window, cx)),
        );
    }

    /// Export every row of `sql` (on `database`) to a file.
    pub fn open_export(
        &mut self,
        sql: String,
        database: Option<String>,
        table: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ctx) = self.data_tool_context(window, cx) else {
            return;
        };
        let title = match &table {
            Some(t) => format!("Export {t}"),
            None => "Export Data".to_string(),
        };
        let key = format!("export:{}:{sql}", database.clone().unwrap_or_default());
        let tool = SavedTool {
            database: database.clone(),
            object: table.clone(),
            sql: Some(sql.clone()),
            ..SavedTool::new("export", key, title)
        };
        self.open_tool(tool, window, cx, move |window, cx| {
            let request = export::ExportRequest {
                sql,
                database,
                table,
            };
            cx.new(|cx| export::ExportPanel::new(ctx, request, window, cx))
        });
    }

    pub fn open_data_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ctx) = self.data_tool_context(window, cx) else {
            return;
        };
        self.open_tool(
            SavedTool::new("data-transfer", "data-transfer", "Data Transfer"),
            window,
            cx,
            move |window, cx| cx.new(|cx| transfer::TransferPanel::new(ctx, window, cx)),
        );
    }
}
