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
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, StyledExt as _, h_flex, v_flex,
};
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
    status_note: Option<String>,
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
                this.load_schemas_and_tables(Vec::new(), window, cx);
            },
        ));
        subs.push(cx.subscribe_in(
            &schema_select,
            window,
            |this, _, _: &SelectEvent<SearchableVec<Choice<String>>>, _window, cx| {
                this.load_tables_only(Vec::new(), cx);
            },
        ));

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
            _load_task: None,
            _run_task: None,
            _subs: subs,
        };
        panel.load_schemas_and_tables(req.tables, window, cx);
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
            let active_schema = if schemas.iter().any(|s| s == "public") {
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
                        this.status_note = Some(format!("Failed to load tables: {e}"));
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
                    Err(e) => this.status_note = Some(format!("Failed to load tables: {e}")),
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
                        this.status_note = Some(msg.clone());
                        Notification::success(msg)
                    }
                    Ok((summary, _, _)) => {
                        let msg = format!(
                            "Dumped {}, {} failed ({})",
                            crate::results::plural(summary.tables_dumped, "table"),
                            summary.failed.len(),
                            summary.failed[0].1
                        );
                        this.status_note = Some(msg.clone());
                        Notification::warning(msg)
                    }
                    Err(rowlens_core::Error::Cancelled) => {
                        let msg = "Dump cancelled. No file was written.".to_string();
                        this.status_note = Some(msg.clone());
                        Notification::warning(msg)
                    }
                    Err(e) => {
                        let msg = format!("Dump failed: {e}");
                        this.status_note = Some(msg.clone());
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

impl Render for DumpPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let busy = self.progress.is_some();

        let mut root = v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .bg(theme.background)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child("Dump / Backup Database"),
                    )
                    .child(div().flex_1())
                    .when_some(self.progress.as_ref(), |this, p| {
                        let done = p.tables_done.load(Ordering::Relaxed);
                        let total = p.tables_total.load(Ordering::Relaxed);
                        let mb = p.bytes_written.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0);
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("Dumping {done}/{total} · {mb:.1} MB")),
                                )
                                .child(
                                    Button::new("dump-cancel")
                                        .cursor_pointer()
                                        .small()
                                        .ghost()
                                        .icon(crate::icons::STOP)
                                        .label("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_dump(cx);
                                        })),
                                ),
                        )
                    })
                    .child(
                        Button::new("dump-start")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::DUMP)
                            .label("Start Dump")
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_dump(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .w(px(crate::pick::TOOLBAR_SELECT_WIDTH))
                            .child(crate::pick::select(&self.db_select)),
                    )
                    .when(self.ctx.kind().per_database_sessions(), |this| {
                        this.child(
                            div()
                                .w(px(crate::pick::TOOLBAR_SELECT_WIDTH))
                                .child(crate::pick::select(&self.schema_select)),
                        )
                    })
                    .child(
                        div()
                            .w(px(crate::pick::SELECT_WIDE_WIDTH))
                            .child(crate::pick::select(&self.content_select)),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.output_input).small()))
                    .child(
                        Checkbox::new("dump-gzip")
                            .cursor_pointer()
                            .small()
                            .label("gzip (.gz)")
                            .checked(self.gzip)
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(|this, v: &bool, window, cx| {
                                this.gzip = *v;
                                this.sync_default_extension(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("dump-browse")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(crate::icons::BROWSE)
                            .label("Browse…")
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.browse_output(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_xs().font_semibold().child(format!(
                        "Tables ({}/{})",
                        self.selected_tables.len(),
                        self.available_tables.len()
                    )))
                    .child(
                        Button::new("dump-sel-all")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(crate::icons::SELECT_ALL)
                            .label("Select all")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_tables =
                                    this.available_tables.iter().cloned().collect();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("dump-sel-none")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(crate::icons::SELECT_NONE)
                            .label("Clear")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_tables.clear();
                                cx.notify();
                            })),
                    )
                    .when(self.loading_tables, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Loading tables…"),
                        )
                    }),
            );

        let mut list = v_flex()
            .id("dump-table-list")
            .flex_1()
            .overflow_y_scroll()
            .border_1()
            .border_color(theme.border)
            .rounded(px(4.))
            .p_2()
            .gap_1();

        for (ix, name) in self.available_tables.iter().enumerate() {
            let checked = self.selected_tables.contains(name);
            let table_name = name.clone();
            list = list.child(
                Checkbox::new(("dump-tbl", ix))
                    .cursor_pointer()
                    .small()
                    .label(name.clone())
                    .checked(checked)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        if *v {
                            this.selected_tables.insert(table_name.clone());
                        } else {
                            this.selected_tables.remove(&table_name);
                        }
                        cx.notify();
                    })),
            );
        }

        root = root.child(list);

        if let Some(note) = &self.status_note {
            root = root.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(note.clone()),
            );
        }

        root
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
