//! Unified Dump / Backup tool tab: replaces separate Backup and Fast Dump
//! actions with one screen supporting Structure+Data / Structure-only /
//! Data-only, per-table selection, Native Parallel (COPY TO STDOUT / batched
//! streaming, SSH-ready) and External CLI (`pg_dump` / `mysqldump` / `sqlite3`).

use crate::pointer::PointerExt as _;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::{DriverKind, TableKind};
use rowlens_drivers::admin::DumpContent;
use rowlens_introspect::introspect_schema;
use rowlens_meta::{dependency_order, generate_dump_ddl};
use rowlens_transfer::{
    ConnectionOpener, DumpFormat, DumpOptions, DumpProgress, dump_schema_parallel,
};

use crate::connection_manager::Choice;
use crate::tool_ui::{self, Tone, matches_filter};
use crate::tools::{ToolContext, ToolEvent};

#[derive(Debug, Clone, Default)]
pub struct DumpRequest {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub tables: Vec<String>,
}

pub struct DumpPanel {
    ctx: ToolContext,
    db_select: Entity<SelectState<SearchableVec<Choice<String>>>>,
    schema_select: Entity<SelectState<SearchableVec<Choice<String>>>>,
    content_select: Entity<SelectState<SearchableVec<Choice<DumpContent>>>>,
    output_input: Entity<InputState>,
    gzip: bool,
    available_tables: Vec<String>,
    selected_tables: BTreeSet<String>,
    loading_tables: bool,
    progress: Option<Arc<DumpProgress>>,
    cancel: Option<Arc<AtomicBool>>,
    /// Outcome of the last run (or load) and how it went.
    status_note: Option<(String, Tone)>,
    /// Narrows the table list by name.
    filter: Entity<InputState>,
    _load_task: Option<Task<()>>,
    _run_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ToolEvent> for DumpPanel {}

impl DumpPanel {
    pub fn new(
        ctx: ToolContext,
        req: DumpRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut db_names: Vec<String> = ctx.databases.read(cx).names().to_vec();
        if db_names.is_empty()
            && let Some(def) = req
                .database
                .clone()
                .or_else(|| ctx.databases.read(cx).default_name().map(str::to_owned))
                .or_else(|| ctx.source.database.clone())
        {
            db_names.push(def);
        }
        let db_choices: Vec<Choice<String>> = db_names
            .iter()
            .map(|n| Choice::new(n.clone(), n.clone()))
            .collect();
        let target_db = req
            .database
            .clone()
            .or_else(|| ctx.source.database.clone())
            .filter(|d| db_choices.iter().any(|c| &c.value == d));
        let db_ix = target_db
            .as_deref()
            .and_then(|d| db_choices.iter().position(|c| c.value == d))
            .or_else(|| (!db_choices.is_empty()).then_some(0))
            .map(IndexPath::new);
        let db_select =
            cx.new(|cx| SelectState::new(db_choices, db_ix, window, cx).searchable(true));

        let initial_schema = req.schema.clone().unwrap_or_else(|| match ctx.kind() {
            DriverKind::Postgres => "public".into(),
            DriverKind::MySql | DriverKind::MongoDb => target_db.clone().unwrap_or_default(),
            DriverKind::Sqlite => "main".into(),
            DriverKind::SqlServer => "dbo".into(),
            DriverKind::Redis => "keys".into(),
        });
        let schema_choices = if initial_schema.is_empty() {
            Vec::new()
        } else {
            vec![Choice::new(initial_schema.clone(), initial_schema)]
        };
        let schema_ix = (!schema_choices.is_empty()).then(|| IndexPath::new(0));
        let schema_select =
            cx.new(|cx| SelectState::new(schema_choices, schema_ix, window, cx).searchable(true));

        let content_select = cx.new(|cx| {
            SelectState::new(
                vec![
                    Choice::new(DumpContent::StructureAndData, "Structure + Data"),
                    Choice::new(DumpContent::StructureOnly, "Structure only (DDL)"),
                    Choice::new(DumpContent::DataOnly, "Data only"),
                ],
                Some(IndexPath::new(0)),
                window,
                cx,
            )
            .searchable(true)
        });
        let base_name = target_db
            .as_deref()
            .and_then(|d| std::path::Path::new(d).file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "backup".into());
        let default_out = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(backup_file_name(&base_name, "sql"));
        let output_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("Output .sql file path");
            st.set_value(default_out.display().to_string(), window, cx);
            st
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &db_select,
            window,
            |this, _, _: &SelectEvent<SearchableVec<Choice<String>>>, window, cx| {
                this.rename_default_output(window, cx);
                this.load_schemas_and_tables(None, Vec::new(), window, cx);
            },
        ));
        subs.push(cx.subscribe_in(
            &schema_select,
            window,
            |this, _, _: &SelectEvent<SearchableVec<Choice<String>>>, _window, cx| {
                this.load_tables_only(Vec::new(), cx);
            },
        ));

        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search tables…"));
        subs.push(cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }));

        let mut panel = Self {
            ctx,
            db_select,
            schema_select,
            content_select,
            output_input,
            gzip: false,
            available_tables: Vec::new(),
            selected_tables: BTreeSet::new(),
            loading_tables: false,
            progress: None,
            cancel: None,
            status_note: None,
            filter,
            _load_task: None,
            _run_task: None,
            _subs: subs,
        };
        panel.load_schemas_and_tables(req.schema, req.tables, window, cx);
        panel
    }

    fn sync_default_extension(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.output_input.read(cx).value().to_string();
        if self.gzip && !cur.ends_with(".gz") {
            self.output_input
                .update(cx, |st, cx| st.set_value(format!("{cur}.gz"), window, cx));
        } else if !self.gzip && cur.ends_with(".gz") {
            let trimmed = cur.trim_end_matches(".gz").to_string();
            self.output_input
                .update(cx, |st, cx| st.set_value(trimmed, window, cx));
        }
    }

    fn load_schemas_and_tables(
        &mut self,
        wanted: Option<String>,
        preselect: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let db = self.db_select.read(cx).selected_value().cloned();
        let ctx = self.ctx.clone();
        self.loading_tables = true;
        cx.notify();

        let task = crate::runtime::run(async move {
            let conn = ctx.open(db.clone()).await?;
            let schemas = match ctx.kind() {
                DriverKind::MySql | DriverKind::MongoDb | DriverKind::Redis => {
                    vec![db.unwrap_or_else(|| "mysql".into())]
                }
                DriverKind::Sqlite => vec!["main".into()],
                DriverKind::SqlServer => {
                    let s = conn.list_schemas().await?;
                    if s.is_empty() { vec!["dbo".into()] } else { s }
                }
                DriverKind::Postgres => {
                    let s = conn.list_schemas().await?;
                    if s.is_empty() {
                        vec!["public".into()]
                    } else {
                        s
                    }
                }
            };
            let active_schema = if let Some(s) = wanted.filter(|w| schemas.contains(w)) {
                s
            } else if schemas.iter().any(|s| s == "public") {
                "public".to_string()
            } else if schemas.iter().any(|s| s == "dbo") {
                "dbo".to_string()
            } else {
                schemas.first().cloned().unwrap_or_default()
            };
            let tables: Vec<String> = conn
                .list_tables(&active_schema)
                .await?
                .into_iter()
                .filter(|t| matches!(t.kind, TableKind::Table))
                .map(|t| t.name)
                .collect();
            Ok::<_, rowlens_core::Error>((schemas, active_schema, tables))
        });

        self._load_task = Some(cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            this.update_in(cx, |this, window, cx| {
                this.loading_tables = false;
                match res {
                    Ok((schemas, active_schema, tables)) => {
                        let choices: Vec<Choice<String>> = schemas
                            .iter()
                            .map(|s| Choice::new(s.clone(), s.clone()))
                            .collect();
                        let ix = schemas
                            .iter()
                            .position(|s| s == &active_schema)
                            .map(IndexPath::new);
                        this.schema_select.update(cx, |st, cx| {
                            st.set_items(choices, window, cx);
                            if let Some(ix) = ix {
                                st.set_selected_index(Some(ix), window, cx);
                            }
                        });
                        this.apply_loaded_tables(tables, &preselect);
                    }
                    Err(e) => {
                        this.status_note = Some((format!("Failed to load tables: {e}"), Tone::Bad));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn load_tables_only(&mut self, preselect: Vec<String>, cx: &mut Context<Self>) {
        let db = self.db_select.read(cx).selected_value().cloned();
        let schema = self
            .schema_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_default();
        let ctx = self.ctx.clone();
        self.loading_tables = true;
        cx.notify();

        let task = crate::runtime::run(async move {
            let conn = ctx.open(db).await?;
            let tables: Vec<String> = conn
                .list_tables(&schema)
                .await?
                .into_iter()
                .filter(|t| matches!(t.kind, TableKind::Table))
                .map(|t| t.name)
                .collect();
            Ok::<_, rowlens_core::Error>(tables)
        });

        self._load_task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| {
                this.loading_tables = false;
                match res {
                    Ok(tables) => this.apply_loaded_tables(tables, &preselect),
                    Err(e) => {
                        this.status_note = Some((format!("Failed to load tables: {e}"), Tone::Bad))
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn apply_loaded_tables(&mut self, tables: Vec<String>, preselect: &[String]) {
        self.available_tables = tables;
        if preselect.is_empty() {
            self.selected_tables = self.available_tables.iter().cloned().collect();
        } else {
            let wanted: BTreeSet<&str> = preselect.iter().map(String::as_str).collect();
            self.selected_tables = self
                .available_tables
                .iter()
                .filter(|t| wanted.contains(t.as_str()))
                .cloned()
                .collect();
        }
    }

    /// File-name stem for the selected database (a SQLite path's stem).
    fn backup_base_name(&self, cx: &App) -> String {
        self.db_select
            .read(cx)
            .selected_value()
            .and_then(|d| std::path::Path::new(d).file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "backup".into())
    }

    /// Another database was picked: rename the output file, keeping its
    /// folder and extension, unless the user typed a name of their own.
    fn rename_default_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = PathBuf::from(self.output_input.read(cx).value().to_string());
        let Some(name) = current
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
        else {
            return;
        };
        let Some((_, rest)) = name.split_once("_backup_") else {
            return;
        };
        let Some((stamp, ext)) = rest.split_once('.') else {
            return;
        };
        let Some((date, ts)) = stamp.split_once('_') else {
            return;
        };
        if date.len() != 8
            || !date.bytes().all(|b| b.is_ascii_digit())
            || ts.is_empty()
            || !ts.bytes().all(|b| b.is_ascii_digit())
        {
            return;
        }
        let renamed = current.with_file_name(backup_file_name(&self.backup_base_name(cx), ext));
        self.output_input.update(cx, |st, cx| {
            st.set_value(renamed.display().to_string(), window, cx)
        });
    }

    fn browse_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let ext = if self.gzip { "sql.gz" } else { "sql" };
        let default_name = backup_file_name(&self.backup_base_name(cx), ext);
        let picked = cx.prompt_for_new_path(&dir, Some(&default_name));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(p))) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.output_input.update(cx, |st, cx| {
                        st.set_value(p.display().to_string(), window, cx);
                    });
                });
            }
        })
        .detach();
    }

    fn start_dump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.progress.is_some() {
            return;
        }
        let db = self.db_select.read(cx).selected_value().cloned();
        let schema = self.schema_select.read(cx).selected_value().cloned();
        let content = self
            .content_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(DumpContent::StructureAndData);
        let output = self.output_input.read(cx).value().trim().to_string();
        if output.is_empty() {
            window.push_notification(Notification::warning("Choose an output path first."), cx);
            return;
        }

        let tables: Vec<String> = self.selected_tables.iter().cloned().collect();
        if tables.is_empty() {
            window.push_notification(
                Notification::warning("Select at least one table to dump."),
                cx,
            );
            return;
        }

        let progress = Arc::new(DumpProgress::default());
        let cancel = Arc::new(AtomicBool::new(false));
        self.progress = Some(progress.clone());
        self.cancel = Some(cancel.clone());
        self.status_note = None;
        cx.notify();

        let ctx = self.ctx.clone();
        let dialect = ctx.dialect();
        let out_file = PathBuf::from(&output);
        let out_display = output;
        let gzip = self.gzip;

        self._run_task = Some(cx.spawn_in(window, async move |this, cx| {
            let progress_bg = progress.clone();
            let cancel_bg = cancel.clone();
            let dump_task = crate::runtime::run(async move {
                let io_err = |e: io::Error| {
                    rowlens_core::Error::Query(rowlens_core::QueryError::new(e.to_string()))
                };
                if let Some(parent) = out_file.parent().filter(|p| !p.as_os_str().is_empty()) {
                    fs::create_dir_all(parent).map_err(io_err)?;
                }

                let conn = ctx.open(db.clone()).await?;
                let schema_name = schema.clone().unwrap_or_default();

                let mut ddl_header = String::from("-- Rowlens SQL Dump\n\n");
                let (mut views_dumped, mut views_skipped) = (0usize, 0usize);
                let mut ddl_footer = String::new();
                // Parents before children, so the INSERTs satisfy foreign keys
                // even where they are checked immediately (SQLite, MySQL).
                let catalog = introspect_schema(&*conn, &schema_name).await?;
                let wanted: BTreeSet<&str> = tables.iter().map(String::as_str).collect();
                let picked: Vec<_> = catalog
                    .tables
                    .iter()
                    .filter(|t| wanted.contains(t.name.as_str()))
                    .collect();
                let mut ordered: Vec<String> = dependency_order(&picked)
                    .iter()
                    .map(|t| t.name.clone())
                    .collect();
                // Tables the catalog did not list still get dumped, last.
                for t in &tables {
                    if !ordered.contains(t) {
                        ordered.push(t.clone());
                    }
                }
                if matches!(
                    content,
                    DumpContent::StructureAndData | DumpContent::StructureOnly
                ) {
                    let (header, footer) = generate_dump_ddl(
                        dialect,
                        (!schema_name.is_empty()).then_some(schema_name.as_str()),
                        &picked,
                        content == DumpContent::StructureAndData,
                    );
                    ddl_header.push_str(&header);
                    let mut footer = footer;
                    // Views last, once their tables exist and are filled. A
                    // partial dump leaves them out: a view may read a table
                    // that is not in the file, and restoring it would fail.
                    if picked.len() == catalog.tables.len() {
                        footer.push_str(&rowlens_meta::generate_dump_views(
                            dialect,
                            (!schema_name.is_empty()).then_some(schema_name.as_str()),
                            &catalog.views,
                        ));
                        views_dumped = catalog.views.len();
                    } else {
                        views_skipped = catalog.views.len();
                    }
                    if !footer.is_empty() {
                        ddl_footer = format!("\n{footer}");
                    }
                }

                let tmp_dir = out_file.with_extension("rowlens_tmp");
                let _ = fs::remove_dir_all(&tmp_dir);
                // Remove the per-table scratch files however this ends.
                struct RemoveDir(PathBuf);
                impl Drop for RemoveDir {
                    fn drop(&mut self) {
                        let _ = fs::remove_dir_all(&self.0);
                    }
                }
                let _cleanup = RemoveDir(tmp_dir.clone());

                let summary = if content == DumpContent::StructureOnly {
                    rowlens_transfer::SchemaDumpStats {
                        tables_dumped: tables.len(),
                        bytes_written: ddl_header.len() as u64,
                        failed: Vec::new(),
                    }
                } else {
                    fs::create_dir_all(&tmp_dir).map_err(io_err)?;
                    let opener: ConnectionOpener = Arc::new(move || {
                        let ctx_inner = ctx.clone();
                        let db_inner = db.clone();
                        Box::pin(async move { ctx_inner.open(db_inner).await })
                    });
                    let opts = DumpOptions {
                        format: DumpFormat::SqlInsert,
                        gzip: false,
                        batch_size: 5_000,
                        jobs: 4,
                    };
                    dump_schema_parallel(
                        opener,
                        schema,
                        tables.clone(),
                        &tmp_dir,
                        opts,
                        Some(progress_bg),
                        Some(cancel_bg),
                    )
                    .await?
                };

                // Merge DDL + per-table INSERT scripts into a single .sql (or .sql.gz).
                let part_files: Vec<PathBuf> = ordered
                    .iter()
                    .map(|t| {
                        let safe_name = t.replace(['/', '\\'], "_");
                        tmp_dir.join(format!("{safe_name}.sql"))
                    })
                    .collect();
                let final_bytes = rowlens_transfer::merge_sql_files(
                    &out_file,
                    &ddl_header,
                    &part_files,
                    &ddl_footer,
                    gzip,
                )
                .map_err(io_err)?;
                Ok((
                    rowlens_transfer::SchemaDumpStats {
                        tables_dumped: summary.tables_dumped,
                        bytes_written: final_bytes,
                        failed: summary.failed,
                    },
                    views_dumped,
                    views_skipped,
                ))
            });

            let mut dump_task = std::pin::pin!(dump_task);
            let result = loop {
                if let std::task::Poll::Ready(r) = futures::poll!(&mut dump_task) {
                    break r;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            };

            let _ = this.update_in(cx, |this, window, cx| {
                this.progress = None;
                this.cancel = None;
                this._run_task = None;
                let note = match result {
                    Ok((summary, views, skipped)) if summary.failed.is_empty() => {
                        let mb = summary.bytes_written as f64 / (1024.0 * 1024.0);
                        use crate::results::plural;
                        let msg = format!(
                            "Dump finished: {}{} ({mb:.1} MB) -> {out_display}{}",
                            plural(summary.tables_dumped, "table"),
                            if views > 0 {
                                format!(", {}", plural(views, "view"))
                            } else {
                                String::new()
                            },
                            if skipped > 0 {
                                format!(
                                    ". {} left out: select every table to include views.",
                                    plural(skipped, "view")
                                )
                            } else {
                                String::new()
                            }
                        );
                        this.status_note = Some((msg.clone(), Tone::Good));
                        Notification::success(msg)
                    }
                    Ok((summary, _, _)) => {
                        let msg = format!(
                            "Dumped {}, {} failed ({})",
                            crate::results::plural(summary.tables_dumped, "table"),
                            summary.failed.len(),
                            summary.failed[0].1
                        );
                        this.status_note = Some((msg.clone(), Tone::Warn));
                        Notification::warning(msg)
                    }
                    Err(rowlens_core::Error::Cancelled) => {
                        let msg = "Dump cancelled. No file was written.".to_string();
                        this.status_note = Some((msg.clone(), Tone::Warn));
                        Notification::warning(msg)
                    }
                    Err(e) => {
                        let msg = format!("Dump failed: {e}");
                        this.status_note = Some((msg.clone(), Tone::Bad));
                        Notification::error(msg)
                    }
                };
                window.push_notification(note, cx);
                cx.notify();
            });
        }));
    }

    fn cancel_dump(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }
}

impl DumpPanel {
    fn render_tables(&self, cx: &mut Context<Self>) -> Div {
        let filter = self.filter.read(cx).value().to_string();
        let shown: Vec<String> = self
            .available_tables
            .iter()
            .filter(|t| matches_filter(t, &filter))
            .cloned()
            .collect();
        let shown_on = shown
            .iter()
            .filter(|t| self.selected_tables.contains(*t))
            .count();
        let all = !shown.is_empty() && shown_on == shown.len();
        let note = if self.loading_tables && self.available_tables.is_empty() {
            Some("Reading the tables…".to_string())
        } else if self.available_tables.is_empty() {
            Some("There are no tables here. Pick another database or schema.".to_string())
        } else if shown.is_empty() {
            Some(format!("No table matches “{filter}”."))
        } else {
            None
        };
        let rows: Vec<Div> = shown
            .iter()
            .enumerate()
            .map(|(ix, name)| {
                let table = name.clone();
                tool_ui::list_row(cx).child(
                    tool_ui::check(
                        ("dump-tbl", ix),
                        name.clone(),
                        self.selected_tables.contains(name),
                    )
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        if *v {
                            this.selected_tables.insert(table.clone());
                        } else {
                            this.selected_tables.remove(&table);
                        }
                        cx.notify();
                    })),
                )
            })
            .collect();
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        tool_ui::check(
                            "dump-all",
                            format!(
                                "{} of {} tables selected",
                                self.selected_tables.len(),
                                self.available_tables.len()
                            ),
                            all,
                        )
                        .indeterminate(!all && shown_on > 0)
                        .disabled(shown.is_empty())
                        .on_click(cx.listener(
                            move |this, _: &bool, _, cx| {
                                for t in &shown {
                                    if all {
                                        this.selected_tables.remove(t);
                                    } else {
                                        this.selected_tables.insert(t.clone());
                                    }
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(200.))
                            .child(Input::new(&self.filter).small().cleanable(true)),
                    ),
            )
            .child(
                tool_ui::list_box("dump-table-list", cx)
                    .child(v_flex().children(rows))
                    .children(note.map(|n| tool_ui::list_note(n, Tone::Muted, cx))),
            )
    }
}

impl Render for DumpPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.progress.is_some();
        let stopping = self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed));
        let (status, tone) = match (&self.progress, &self.status_note) {
            (Some(p), _) => {
                let done = p.tables_done.load(Ordering::Relaxed);
                let total = p.tables_total.load(Ordering::Relaxed);
                let mb = p.bytes_written.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0);
                (
                    format!("{done} of {total} tables done · {mb:.1} MB"),
                    Tone::Normal,
                )
            }
            (None, Some((note, tone))) => (note.clone(), *tone),
            (None, None) => (
                "Writes the selected tables to one .sql file that Restore can run.".to_string(),
                Tone::Muted,
            ),
        };
        let source = tool_ui::side("Dump from", Some(self.ctx.source.environment), cx)
            .child(tool_ui::fixed_connection(
                self.ctx.source.display_name(),
                cx,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        tool_ui::field("Database", crate::pick::select(&self.db_select), cx)
                            .flex_1(),
                    )
                    .when(self.ctx.kind().per_database_sessions(), |this| {
                        this.child(
                            tool_ui::field("Schema", crate::pick::select(&self.schema_select), cx)
                                .flex_1(),
                        )
                    }),
            );
        let target = tool_ui::side("Save to", None, cx)
            .child(tool_ui::file_field(
                "File",
                &self.output_input,
                tool_ui::browse_button("dump-browse")
                    .disabled(busy)
                    .pointer_if(!busy)
                    .on_click(cx.listener(|this, _, window, cx| this.browse_output(window, cx))),
                cx,
            ))
            .child(tool_ui::field(
                "Content",
                crate::pick::select(&self.content_select),
                cx,
            ));
        let options = tool_ui::options().child(
            tool_ui::check("dump-gzip", "gzip (.gz)", self.gzip)
                .disabled(busy)
                .pointer_if(!busy)
                .on_click(cx.listener(|this, v: &bool, window, cx| {
                    this.gzip = *v;
                    this.sync_default_extension(window, cx);
                    cx.notify();
                })),
        );
        let footer = tool_ui::footer(cx).child(
            tool_ui::status_row(status, tone, cx)
                .when(busy, |this| {
                    this.child(
                        tool_ui::stop_button("dump-cancel", stopping)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_dump(cx))),
                    )
                })
                .when(!busy, |this| {
                    this.child(
                        Button::new("dump-start")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::DUMP)
                            .label("Dump")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.start_dump(window, cx)),
                            ),
                    )
                }),
        );
        tool_ui::page(
            tool_ui::content()
                .child(tool_ui::heading("Dump a database to a file"))
                .child(tool_ui::sides(source, target, cx))
                .child(options)
                .child(self.render_tables(cx)),
            footer,
            cx,
        )
    }
}

/// `<db>_backup_<ddMMyyyy>_<timestamp>.<ext>`, dated now.
fn backup_file_name(db: &str, ext: &str) -> String {
    backup_file_name_at(db, ext, chrono::Local::now())
}

fn backup_file_name_at<Tz: chrono::TimeZone>(
    db: &str,
    ext: &str,
    now: chrono::DateTime<Tz>,
) -> String
where
    Tz::Offset: std::fmt::Display,
{
    format!(
        "{db}_backup_{}_{}.{ext}",
        now.format("%d%m%Y"),
        now.timestamp()
    )
}

#[cfg(test)]
mod backup_name_tests {
    use chrono::TimeZone as _;

    #[test]
    fn names_the_dump_after_the_database_day_and_timestamp() {
        let now = chrono::Utc
            .with_ymd_and_hms(2026, 3, 7, 12, 34, 56)
            .unwrap();
        let ts = now.timestamp();
        assert_eq!(
            super::backup_file_name_at("shop", "sql", now),
            format!("shop_backup_07032026_{ts}.sql")
        );
        assert_eq!(
            super::backup_file_name_at("shop", "sql.gz", now),
            format!("shop_backup_07032026_{ts}.sql.gz")
        );
    }
}

#[cfg(test)]
mod ui_tests {
    use std::time::{Duration, Instant};

    use gpui_kit::{AppContext as _, TestAppContext};
    use rowlens_core::ConnectionConfig;

    use super::{DumpPanel, DumpRequest};
    use crate::connections::Source;
    use crate::databases::Databases;
    use crate::tools::ToolContext;

    /// "Dump Table…" on a table outside `public` opens on its own schema.
    #[gpui_kit::test]
    fn opens_on_the_schema_of_the_table(cx: &mut TestAppContext) {
        let Ok(url) = std::env::var("ROWLENS_TEST_PG_URL") else {
            eprintln!("ROWLENS_TEST_PG_URL not set; skipping");
            return;
        };
        crate::test_support::isolate_config_dir();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let config = ConnectionConfig::from_url(&url).unwrap();
        let est = futures::executor::block_on(Source::establish(config, false)).expect("connect");
        for sql in [
            "DROP SCHEMA IF EXISTS rl_dump_ui CASCADE",
            "CREATE SCHEMA rl_dump_ui",
            "CREATE TABLE rl_dump_ui.only_here (id int)",
            "CREATE TABLE rl_dump_ui.not_picked (id int)",
        ] {
            let conn = est.conn.clone();
            futures::executor::block_on(crate::runtime::run(async move {
                crate::edit::collect(&*conn, sql).await
            }))
            .expect("setup");
        }
        let (_window, panel) = cx.update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                let databases = cx.new(Databases::new);
                let ctx = ToolContext {
                    source: est.source.clone(),
                    databases,
                };
                let request = DumpRequest {
                    database: None,
                    schema: Some("rl_dump_ui".into()),
                    tables: vec!["only_here".into()],
                };
                cx.new(|cx| DumpPanel::new(ctx, request, window, cx))
            })
            .expect("window")
        });
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if cx.read_entity(&panel, |p, _| !p.loading_tables) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.read_entity(&panel, |p, cx| {
            assert_eq!(
                p.schema_select
                    .read(cx)
                    .selected_value()
                    .map(String::as_str),
                Some("rl_dump_ui")
            );
            assert_eq!(p.available_tables.len(), 2);
            assert_eq!(p.selected_tables.iter().collect::<Vec<_>>(), ["only_here"]);
        });
    }
}
