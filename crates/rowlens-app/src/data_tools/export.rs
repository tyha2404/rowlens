//! Full export tool tab: re-run a statement (a result's query, or a whole
//! table) on a dedicated session and stream every row straight into a file
//! through `rowlens-export` — never through the grid — with progress, Cancel
//! and format options (delimiter, header, NULL text, gzip, SQL table name).

use crate::pick;
use gpui_kit::prelude::FluentBuilder as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Input, InputState};
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Sizable as _};
use gpui_kit::*;
use rowlens_core::{DriverKind, Error};
use rowlens_export::{Format, Options};
use rowlens_transfer::{DriverSource, ExportSink, TransferOptions, run_transfer};

use super::endpoint::{Progress, Tracked, current_defaults};
use crate::connection_manager::Choice;
use crate::runtime;
use crate::tool_ui::{self, Tone};
use crate::tools::{ToolContext, ToolEvent};

/// Rows fetched and written per batch.
const BATCH: usize = 5000;

enum Status {
    Idle,
    Busy,
    Done(String),
    Error(String),
}

/// What to export when the tab opens.
pub struct ExportRequest {
    pub sql: String,
    pub database: Option<String>,
    /// Default table name for SQL formats / the file name.
    pub table: Option<String>,
}

pub struct ExportPanel {
    ctx: ToolContext,
    sql: Entity<EditorState>,
    database: Entity<InputState>,
    format: Entity<SelectState<SearchableVec<Choice<Format>>>>,
    delimiter: Entity<InputState>,
    null_text: Entity<InputState>,
    table: Entity<InputState>,
    path: Entity<InputState>,
    header: bool,
    gzip: bool,
    status: Status,
    progress: Option<Progress>,
    started: Option<Instant>,
    elapsed: Option<Duration>,
    _task: Option<Task<()>>,
    _poll: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<ToolEvent> for ExportPanel {}

fn default_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `path` with the extension of `format` (keeping a `.gz` suffix choice).
fn with_extension(path: &str, format: Format, gzip: bool) -> String {
    let mut p = path.trim().to_string();
    if let Some(stripped) = p.strip_suffix(".gz") {
        p = stripped.to_string();
    }
    let pb = PathBuf::from(&p);
    let stem = pb
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".into());
    let mut out = pb
        .with_file_name(format!("{stem}.{}", format.extension()))
        .display()
        .to_string();
    if gzip && format != Format::Xlsx {
        out.push_str(".gz");
    }
    out
}

/// An export runs its statement on a session of its own, without asking: it
/// must be one statement that only reads.
fn exportable(sql: &str, kind: DriverKind) -> Result<(), String> {
    let (count, reads) = match crate::tools::command_style(kind) {
        Some(style) => (
            rowlens_sql::split_commands(sql, style).len(),
            !rowlens_sql::analyze_command(sql, style).modifies,
        ),
        None => {
            let dialect = crate::tools::dialect_of(kind);
            let reads = rowlens_sql::analyze(sql, dialect).kind
                == rowlens_sql::StatementKind::Query
                && !rowlens_sql::analyze(sql, dialect).modifies
                && (kind != DriverKind::SqlServer
                    || rowlens_sql::check_tsql_read_only(sql).is_ok());
            (rowlens_sql::split(sql, dialect).len(), reads)
        }
    };
    if count != 1 {
        return Err("Export one statement at a time: keep a single query here.".into());
    }
    if !reads {
        return Err(
            "Only queries can be exported, and this statement changes data. Run it in a console."
                .into(),
        );
    }
    Ok(())
}

impl ExportPanel {
    pub fn new(
        ctx: ToolContext,
        request: ExportRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (db, _) = current_defaults(&ctx, cx);
        let input = |placeholder: &'static str,
                     value: String,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let base = request
            .table
            .as_deref()
            .map(|t| t.rsplit('.').next().unwrap_or(t).to_owned())
            .unwrap_or_else(|| "export".into());
        let sql_text = request.sql.clone();
        let sql = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(true)
                .soft_wrap(true)
                .language("sql")
                .default_value(sql_text)
        });
        let database = input(
            "database (default)",
            request.database.or(db).unwrap_or_default(),
            window,
            cx,
        );
        let formats: Vec<Choice<Format>> = Format::FILES
            .into_iter()
            .chain([Format::SqlUpsert])
            .map(|f| Choice::new(f, f.to_string()))
            .collect();
        let format = cx.new(|cx| {
            SelectState::new(formats, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let delimiter = input("delimiter", ",".into(), window, cx);
        let null_text = input("(empty)", String::new(), window, cx);
        let table = input(
            "table name (SQL formats)",
            request.table.unwrap_or_else(|| "my_table".into()),
            window,
            cx,
        );
        let path = input(
            "output file",
            default_dir()
                .join(format!("{base}.csv"))
                .display()
                .to_string(),
            window,
            cx,
        );
        let subscription = cx.subscribe_in(
            &format,
            window,
            |this, _, event: &SelectEvent<SearchableVec<Choice<Format>>>, window, cx| {
                if let SelectEvent::Confirm(Some(f)) = event {
                    let f = *f;
                    if f == Format::Xlsx {
                        this.gzip = false;
                    }
                    this.update_extension(f, window, cx);
                }
            },
        );
        Self {
            ctx,
            sql,
            database,
            format,
            delimiter,
            null_text,
            table,
            path,
            header: true,
            gzip: false,
            status: Status::Idle,
            progress: None,
            started: None,
            elapsed: None,
            _task: None,
            _poll: None,
            _subscription: subscription,
        }
    }

    fn selected_format(&self, cx: &App) -> Format {
        self.format
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(Format::Csv)
    }

    fn update_extension(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let path = with_extension(&self.path.read(cx).value(), format, self.gzip);
        self.path.update(cx, |i, cx| i.set_value(path, window, cx));
        cx.notify();
    }

    fn busy(&self) -> bool {
        matches!(self.status, Status::Busy)
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sql = self
            .sql
            .read(cx)
            .value()
            .trim()
            .trim_end_matches(';')
            .to_string();
        if sql.is_empty() {
            self.status = Status::Error("Enter the statement to export.".into());
            return cx.notify();
        }
        if let Err(why) = exportable(&sql, self.ctx.kind()) {
            self.status = Status::Error(why);
            return cx.notify();
        }
        let path = PathBuf::from(self.path.read(cx).value().trim());
        if path.as_os_str().is_empty() {
            self.status = Status::Error("Enter the output file.".into());
            return cx.notify();
        }
        // A bare name goes to the downloads folder, not the working directory.
        let path = if path.is_relative() {
            default_dir().join(path)
        } else {
            path
        };
        let format = self.selected_format(cx);
        let delimiter = self.delimiter.read(cx).value().to_string();
        let delimiter = match delimiter.as_str() {
            "\\t" | "tab" => b'\t',
            d if d.len() == 1 => d.as_bytes()[0],
            _ => {
                self.status = Status::Error("The delimiter must be one character (or \\t).".into());
                return cx.notify();
            }
        };
        let table = self.table.read(cx).value().trim().to_string();
        let options = Options {
            table: if table.is_empty() {
                "my_table".into()
            } else {
                table
            },
            dialect: self.ctx.dialect(),
            header: self.header,
            rows_per_insert: 500,
            identity_insert: false,
            key_columns: Vec::new(),
            delimiter,
            null_text: self.null_text.read(cx).value().to_string(),
        };
        let gzip = self.gzip && format != Format::Xlsx;
        let database =
            Some(self.database.read(cx).value().trim().to_string()).filter(|s| !s.is_empty());
        let ctx = self.ctx.clone();
        let progress = Progress::default();
        self.progress = Some(progress.clone());
        self.status = Status::Busy;
        self.started = Some(Instant::now());
        self.elapsed = None;
        cx.notify();
        self._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let running = this
                    .update(cx, |this, cx| {
                        cx.notify();
                        this.busy()
                    })
                    .unwrap_or(false);
                if !running {
                    break;
                }
            }
        }));
        let target = path.clone();
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = runtime::run(async move {
                let conn = ctx.open(database).await?;
                let mut options = options;
                if format == Format::SqlUpsert {
                    // Key columns: the primary key of the table named in
                    // the options, when it can be found.
                    let (schema, name) = match options.table.rsplit_once('.') {
                        Some((s, n)) => (s.to_string(), n.to_string()),
                        None => (String::new(), options.table.clone()),
                    };
                    let schema = if schema.is_empty() {
                        conn.current_schema()
                            .await
                            .ok()
                            .flatten()
                            .unwrap_or_default()
                    } else {
                        schema
                    };
                    if let Some(t) =
                        rowlens_introspect::introspect_table(&*conn, &schema, &name).await?
                    {
                        options.key_columns = rowlens_meta::primary_key_columns(&t);
                    }
                }
                let mut source = Tracked {
                    inner: DriverSource::query(conn, sql, Vec::new()).with_fetch_size(BATCH),
                    progress,
                    pick: None,
                };
                let mut sink = ExportSink::new(&target, format, options, gzip);
                run_transfer(
                    &mut source,
                    &mut sink,
                    &TransferOptions {
                        batch_size: BATCH,
                        ..TransferOptions::default()
                    },
                )
                .await
            })
            .await;
            this.update(cx, |this, cx| {
                this.elapsed = this.started.map(|s| s.elapsed());
                this.status = match result {
                    Ok(stats) => Status::Done(format!(
                        "Exported {} to {} in {}.",
                        crate::results::plural(stats.rows_written, "row"),
                        path.display(),
                        crate::results::format_ms(this.elapsed.map_or(0, |d| d.as_millis() as u64))
                    )),
                    Err(Error::Cancelled) => Status::Error(format!(
                        "Cancelled after {} row(s); the partial file was removed.",
                        this.progress.as_ref().map_or(0, Progress::rows)
                    )),
                    Err(e) => Status::Error(format!("Export failed (no file written): {e}")),
                };
                cx.notify();
            })
            .ok();
        }));
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = PathBuf::from(self.path.read(cx).value().trim());
        let dir = current
            .parent()
            .filter(|p| p.is_dir())
            .map(PathBuf::from)
            .unwrap_or_else(default_dir);
        let name = current
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let picked = cx.prompt_for_new_path(&dir, name.as_deref());
        let input = self.path.clone();
        cx.spawn_in(window, async move |_, cx| {
            let message = match picked.await {
                Ok(Ok(Some(path))) => {
                    let text = path.display().to_string();
                    cx.update(|window, cx| {
                        input.update(cx, |i, cx| i.set_value(text, window, cx));
                    })
                    .ok();
                    return;
                }
                Ok(Ok(None)) => return,
                Ok(Err(e)) => format!("Cannot open the save dialog ({e}); type the path instead."),
                Err(_) => "Cannot open the save dialog; type the path instead.".into(),
            };
            cx.update(|window, cx| super::endpoint::notify(window, cx, message, true))
                .ok();
        })
        .detach();
    }
}

impl Render for ExportPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy();
        let format = self.selected_format(cx);
        let rows = self.progress.as_ref().map_or(0, Progress::rows);
        let (status, tone) = match &self.status {
            Status::Idle => (
                "Every row of the statement is exported (re-run on a new session), streamed to the file."
                    .to_string(),
                Tone::Muted,
            ),
            Status::Busy => {
                let secs = self.started.map_or(0.0, |s| s.elapsed().as_secs_f64());
                let rate = if secs > 0.0 { rows as f64 / secs } else { 0.0 };
                (
                    format!("Exporting… {} written · {secs:.0} s · {rate:.0} rows/s", crate::results::plural(rows, "row")),
                    Tone::Muted,
                )
            }
            Status::Done(s) => (s.clone(), Tone::Good),
            Status::Error(s) => (s.clone(), Tone::Bad),
        };
        let delimited = matches!(format, Format::Csv | Format::Tsv);
        let sql_format = matches!(format, Format::SqlInsert | Format::SqlUpsert);
        let stopping = self.progress.as_ref().is_some_and(Progress::cancelled);
        let source = tool_ui::side("Export from", Some(self.ctx.source.environment), cx)
            .child(tool_ui::fixed_connection(
                self.ctx.source.display_name(),
                cx,
            ))
            .when(self.ctx.kind() != DriverKind::Sqlite, |this| {
                this.child(tool_ui::field(
                    "Database",
                    pick::dropdown(
                        "exp-db-pick",
                        &self.database,
                        150.,
                        "Pick a database",
                        pick::databases(&self.ctx),
                        cx,
                    )
                    .w_full(),
                    cx,
                ))
            });
        let target = tool_ui::side("Save to", None, cx)
            .child(tool_ui::file_field(
                "File",
                &self.path,
                tool_ui::browse_button("exp-browse")
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                cx,
            ))
            .child(tool_ui::field("Format", pick::select(&self.format), cx));
        // Only the options the chosen format has.
        let options = tool_ui::options()
            .when(format == Format::Csv, |this| {
                this.child(tool_ui::field(
                    "Delimiter",
                    pick::dropdown(
                        "exp-delim-pick",
                        &self.delimiter,
                        160.,
                        "Pick a delimiter",
                        pick::labeled(pick::DELIMITERS),
                        cx,
                    ),
                    cx,
                ))
            })
            .when(delimited, |this| {
                this.child(tool_ui::field(
                    "NULL as",
                    pick::dropdown_empty(
                        "exp-null-pick",
                        &self.null_text,
                        160.,
                        "How NULL is written",
                        pick::labeled(pick::NULL_TEXTS),
                        "(empty)",
                        cx,
                    ),
                    cx,
                ))
            })
            .when(sql_format, |this| {
                this.child(tool_ui::field(
                    "Table name in the SQL",
                    div().w(px(240.)).child(Input::new(&self.table).small()),
                    cx,
                ))
            })
            .when(delimited || format == Format::Xlsx, |this| {
                this.child(
                    tool_ui::check("exp-header", "Header row", self.header).on_click(cx.listener(
                        |this, v: &bool, _, cx| {
                            this.header = *v;
                            cx.notify();
                        },
                    )),
                )
            })
            .when(format != Format::Xlsx, |this| {
                this.child(
                    tool_ui::check("exp-gzip", "gzip (.gz)", self.gzip).on_click(cx.listener(
                        |this, v: &bool, window, cx| {
                            this.gzip = *v;
                            let f = this.selected_format(cx);
                            this.update_extension(f, window, cx);
                        },
                    )),
                )
            });
        let footer =
            tool_ui::footer(cx).child(
                tool_ui::status_row(status, tone, cx)
                    .when(busy, |this| {
                        this.child(tool_ui::stop_button("exp-cancel", stopping).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(p) = &this.progress {
                                    p.cancel();
                                }
                                cx.notify();
                            }),
                        ))
                    })
                    .when(!busy, |this| {
                        this.child(
                            Button::new("exp-run")
                                .cursor_pointer()
                                .small()
                                .primary()
                                .icon(crate::icons::EXPORT)
                                .label("Export all rows")
                                .on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
                        )
                    }),
            );
        tool_ui::page(
            tool_ui::content()
                .child(tool_ui::heading("Export every row to a file"))
                .child(tool_ui::sides(source, target, cx))
                .child(options)
                .child(tool_ui::heading("Statement"))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(Editor::new(&self.sql).h_full()),
                ),
            footer,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{DriverKind, exportable};
    use super::{Format, with_extension};

    #[test]
    fn only_single_reads_are_exported() {
        let pg = DriverKind::Postgres;
        assert!(exportable("SELECT * FROM t", pg).is_ok());
        assert!(exportable("WITH a AS (SELECT 1) SELECT * FROM a", pg).is_ok());
        for sql in [
            "DELETE FROM t",
            "DELETE FROM t RETURNING *",
            "SELECT 1; SELECT 2",
            "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
            "EXPLAIN ANALYZE DELETE FROM t",
            "SELECT * INTO copy FROM t",
            "DROP TABLE t",
        ] {
            assert!(exportable(sql, pg).is_err(), "{sql}");
        }
        let ms = DriverKind::SqlServer;
        assert!(exportable("SELECT TOP 5 * FROM t", ms).is_ok());
        assert!(exportable("SELECT * INTO copy FROM t", ms).is_err());
        assert!(exportable("EXEC do_things", ms).is_err());
        assert!(exportable(r#"{"find": "t"}"#, DriverKind::MongoDb).is_ok());
        assert!(exportable(r#"{"drop": "t"}"#, DriverKind::MongoDb).is_err());
    }

    #[test]
    fn extension_follows_format_and_gzip() {
        assert_eq!(
            with_extension("/tmp/users.csv", Format::Json, false),
            "/tmp/users.json"
        );
        assert_eq!(
            with_extension("/tmp/users.csv", Format::Csv, true),
            "/tmp/users.csv.gz"
        );
        assert_eq!(
            with_extension("/tmp/users.csv.gz", Format::Xlsx, true),
            "/tmp/users.xlsx"
        );
        assert_eq!(
            with_extension("/tmp/users.csv.gz", Format::Tsv, false),
            "/tmp/users.tsv"
        );
    }
}
