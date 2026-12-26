//! Data Transfer tool tab: copy several tables of a schema of the current
//! connection to another (or the same) connection. Missing tables are
//! created with mapped column types (PostgreSQL ⇄ MySQL ⇄ SQLite), rows are
//! copied in foreign-key dependency order (optionally several tables at
//! once), foreign keys are added after the data, and every table's row count
//! is verified. Configurations can be saved as presets and re-run.

use crate::pick;
use crate::pointer::PointerExt as _;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::select::{SearchableVec, SelectEvent};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::{ConnectionConfig, Error};

use super::endpoint::{
    Endpoint, EndpointId, EndpointPicker, Resolved, current_defaults, endpoint_choices, notify,
};
use super::logic::group_digits;
use super::multi::{self, MultiOptions, MultiRun, Opener, TableState, TableStatus};
use super::presets::{self, TransferPreset};
use crate::connection_manager::Choice;
use crate::results::plural;
use crate::runtime;
use crate::tool_ui::{self, Tone, matches_filter};
use crate::tools::{ToolContext, ToolEvent};

/// The source tables are listed again this long after the last change
/// of the database or schema.
const RELOAD_DELAY: Duration = Duration::from_millis(150);

/// The last thing that happened, shown at the bottom.
enum Status {
    /// Nothing to report: what would be copied, or what is missing for it.
    Idle,
    Previewing,
    Copying,
    Info(String),
    Error(String),
}

pub struct TransferPanel {
    ctx: ToolContext,
    database: Entity<InputState>,
    schema: Entity<InputState>,
    target: EndpointPicker,
    batch: Entity<InputState>,
    parallel: Entity<InputState>,
    preset_name: Entity<InputState>,
    /// Tables of the source schema and whether they are selected.
    tables: Vec<(String, bool)>,
    /// Narrows the table list by name.
    filter: Entity<InputState>,
    loading: bool,
    load_error: Option<String>,
    create: bool,
    truncate: bool,
    foreign_keys: bool,
    /// Parallel and batch size stay folded away until asked for.
    more_options: bool,
    ddl: Entity<EditorState>,
    /// The SQL preview is open; true once the setup changed after it was made.
    preview: Option<bool>,
    show_log: bool,
    status: Status,
    run: Option<MultiRun>,
    started: Option<Instant>,
    _load: Option<Task<()>>,
    _task: Option<Task<()>>,
    _poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// A table during and after a run: `(rows, what is happening, color)`.
fn describe(st: &TableStatus) -> (String, String, Tone) {
    let read = st.rows.load(Ordering::Relaxed);
    let rows = match (&st.state, st.source_rows) {
        (TableState::Copying, Some(total)) => {
            format!("{} / {}", group_digits(read), group_digits(total))
        }
        (TableState::Done, _) => group_digits(st.verified.unwrap_or(read)),
        _ => String::new(),
    };
    let (text, tone) = match &st.state {
        TableState::Pending => ("Waiting".to_string(), Tone::Muted),
        TableState::Creating => ("Creating the table".into(), Tone::Normal),
        TableState::Copying => ("Copying".into(), Tone::Normal),
        TableState::Done if st.ok() && st.created => (
            "Copied to a new table, row count checked".into(),
            Tone::Good,
        ),
        TableState::Done if st.ok() => ("Copied, row count checked".into(), Tone::Good),
        TableState::Done => (
            format!(
                "Row counts differ: {} in the source, {} copied",
                st.source_rows.map_or("?".into(), group_digits),
                st.verified.map_or("?".into(), group_digits),
            ),
            Tone::Bad,
        ),
        TableState::Failed(e) => (format!("Failed: {e}"), Tone::Bad),
        TableState::Skipped(e) => (format!("Skipped: {e}"), Tone::Bad),
    };
    (rows, text, tone)
}

/// Tables of a new list with their selection: all of them, or only the ones
/// in `keep`.
fn with_selection(names: Vec<String>, keep: Option<&[String]>) -> Vec<(String, bool)> {
    names
        .into_iter()
        .map(|n| {
            let on = keep.is_none_or(|k| k.contains(&n));
            (n, on)
        })
        .collect()
}

impl EventEmitter<ToolEvent> for TransferPanel {}

/// A URL endpoint as stored in a preset (no password).
fn url_key(url: &str) -> String {
    ConnectionConfig::from_url(url)
        .map(|c| c.display_target())
        .unwrap_or_default()
}

fn endpoint_key(id: &EndpointId) -> String {
    match id {
        EndpointId::Current | EndpointId::Snapshot => "current".into(),
        EndpointId::Saved(id) => format!("saved:{id}"),
        EndpointId::Url(url) => format!("url:{}", url_key(url)),
    }
}

impl TransferPanel {
    pub fn new(ctx: ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (db, schema) = current_defaults(&ctx, cx);
        let field = |placeholder: &'static str,
                     value: String,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let database = field("database (default)", db.unwrap_or_default(), window, cx);
        let schema = field("schema", schema, window, cx);
        let batch = field("batch size", "1000".into(), window, cx);
        let parallel = field("parallel", "1".into(), window, cx);
        let preset_name = field("Name, for example: nightly copy", String::new(), window, cx);
        let filter = field("Search tables…", String::new(), window, cx);
        let target = EndpointPicker::new("tr-tgt", ctx.clone(), false, false, window, cx);
        let ddl = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(true)
                .soft_wrap(false)
                .language("sql")
        });
        let mut subscriptions = Vec::new();
        for input in [&database, &schema] {
            subscriptions.push(cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.changed(cx);
                    this.load_tables(None, cx);
                }
            }));
        }
        for input in [&target.database, &target.schema, &batch, &parallel] {
            subscriptions.push(cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.changed(cx);
                }
            }));
        }
        subscriptions.push(cx.subscribe(
            &target.select,
            |this, _, _: &SelectEvent<SearchableVec<Choice<EndpointId>>>, cx| this.changed(cx),
        ));
        subscriptions.push(cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify()));
        subscriptions.push(cx.subscribe_in(
            &preset_name,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_preset(window, cx);
                }
            },
        ));
        let mut this = Self {
            ctx,
            database,
            schema,
            target,
            batch,
            parallel,
            preset_name,
            tables: Vec::new(),
            filter,
            loading: false,
            load_error: None,
            create: true,
            truncate: false,
            foreign_keys: true,
            more_options: false,
            ddl,
            preview: None,
            show_log: false,
            status: Status::Idle,
            run: None,
            started: None,
            _load: None,
            _task: None,
            _poll: None,
            _subscriptions: subscriptions,
        };
        this.load_tables(None, cx);
        this
    }

    fn text(&self, input: &Entity<InputState>, cx: &App) -> String {
        input.read(cx).value().trim().to_string()
    }

    fn fail(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.status = Status::Error(message.into());
        cx.notify();
    }

    fn busy(&self) -> bool {
        matches!(self.status, Status::Previewing | Status::Copying)
    }

    /// The setup changed: an old message or preview no longer describes it.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.status = Status::Idle;
        }
        if let Some(stale) = &mut self.preview {
            *stale = true;
        }
        cx.notify();
    }

    fn selected(&self) -> Vec<String> {
        self.tables
            .iter()
            .filter(|(_, on)| *on)
            .map(|(n, _)| n.clone())
            .collect()
    }

    fn is_same_place(&self, cx: &App) -> bool {
        self.target.is_current_place(
            &self.text(&self.database, cx),
            &self.text(&self.schema, cx),
            cx,
        )
    }

    /// What is still missing before anything can be copied.
    fn missing(&self, cx: &App) -> Option<&'static str> {
        if self.is_same_place(cx) {
            Some("Choose where to copy to: another connection, database or schema.")
        } else if self.loading {
            Some("Reading the tables…")
        } else if !self.tables.iter().any(|(_, on)| *on) {
            Some("Select at least one table.")
        } else {
            None
        }
    }

    fn source_database(&self, cx: &App) -> Option<String> {
        Some(self.text(&self.database, cx)).filter(|s| !s.is_empty())
    }

    /// List the source tables, selecting all of them or only those in `keep`.
    fn load_tables(&mut self, keep: Option<Vec<String>>, cx: &mut Context<Self>) {
        let schema = self.text(&self.schema, cx);
        let database = self.source_database(cx);
        let ctx = self.ctx.clone();
        self.loading = true;
        self.load_error = None;
        cx.notify();
        // Replacing the task drops an older request, so its answer cannot
        // overwrite this one.
        self._load = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RELOAD_DELAY).await;
            let result = runtime::run(async move {
                let conn = ctx.open(database).await?;
                conn.list_tables(&schema).await
            })
            .await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(list) => {
                        let names: Vec<String> = list
                            .into_iter()
                            .filter(|t| t.kind == rowlens_core::TableKind::Table)
                            .map(|t| t.name)
                            .collect();
                        let gone = keep.iter().flatten().filter(|k| !names.contains(k)).count();
                        this.tables = with_selection(names, keep.as_deref());
                        if gone > 0 && !this.busy() {
                            this.status = Status::Error(format!(
                                "{} no longer in the source.",
                                plural(gone, "selected table")
                            ));
                        }
                    }
                    Err(e) => {
                        this.tables.clear();
                        this.load_error = Some(e.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn options(&self, cx: &App) -> Result<(MultiOptions, Endpoint, Option<String>), String> {
        // Judge the target by its current settings, not the remembered ones.
        self.target.refresh();
        if let Some(missing) = self.missing(cx) {
            return Err(missing.into());
        }
        let tables = self.selected();
        let batch_size: usize = match self.text(&self.batch, cx).parse() {
            Ok(n) if n > 0 => n,
            _ => return Err("Rows per batch must be a positive number.".into()),
        };
        let parallel: usize = match self.text(&self.parallel, cx).parse() {
            Ok(n) if (1..=8).contains(&n) => n,
            _ => return Err("Tables at once must be between 1 and 8.".into()),
        };
        let Resolved::Connection {
            endpoint,
            database,
            schema,
            ..
        } = self.target.resolve(cx)?
        else {
            return Err("The target must be a connection.".into());
        };
        Ok((
            MultiOptions {
                source_schema: self.text(&self.schema, cx),
                target_schema: schema,
                tables,
                batch_size,
                create_missing: self.create,
                truncate: self.truncate,
                foreign_keys: self.foreign_keys,
                parallel,
            },
            endpoint,
            database,
        ))
    }

    fn openers(&self, cx: &App, endpoint: Endpoint, database: Option<String>) -> (Opener, Opener) {
        let ctx = self.ctx.clone();
        let source_db = self.source_database(cx);
        let open_source: Opener = Arc::new(move || {
            let (ctx, db) = (ctx.clone(), source_db.clone());
            Box::pin(async move {
                let conn = ctx.open(db).await?;
                Ok((
                    conn,
                    Arc::new(ctx.source.clone()) as Arc<dyn std::any::Any + Send + Sync>,
                ))
            })
        });
        let open_target: Opener = Arc::new(move || {
            let (endpoint, db) = (endpoint.clone(), database.clone());
            Box::pin(async move {
                let opened = endpoint.open(db).await?;
                let conn = opened.conn.clone();
                Ok((
                    conn,
                    Arc::new(opened) as Arc<dyn std::any::Any + Send + Sync>,
                ))
            })
        });
        (open_source, open_target)
    }

    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (options, endpoint, database) = match self.options(cx) {
            Ok(o) => o,
            Err(e) => return self.fail(e, cx),
        };
        let (open_source, open_target) = self.openers(cx, endpoint, database);
        self.status = Status::Previewing;
        cx.notify();
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = runtime::run(async move {
                let (src, _a) = open_source().await?;
                let (tgt, _b) = open_target().await?;
                let plan = multi::plan(&*src, &*tgt, &options).await?;
                Ok(plan.script(&options))
            })
            .await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(script) => {
                    this.ddl.update(cx, |e, cx| e.set_value(script, window, cx));
                    this.preview = Some(false);
                    this.status = Status::Idle;
                    cx.notify();
                }
                Err(e) => this.fail(e.to_string(), cx),
            })
            .ok();
        }));
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (options, endpoint) = match self.options(cx) {
            Ok((options, endpoint, _)) => (options, endpoint),
            Err(e) => return self.fail(e, cx),
        };
        if endpoint.read_only() {
            return self.fail(
                "The target connection is read-only. Pick another one to copy into.",
                cx,
            );
        }
        let this = cx.entity().downgrade();
        let run = move |window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.start_now(window, cx)).ok();
        };
        let tables = plural(options.tables.len(), "table");
        let target = endpoint.label();
        let production = endpoint.is_production();
        if self.truncate {
            // Deleting rows is always asked about, not only on Production.
            let title = if production {
                "Delete rows in PRODUCTION?"
            } else {
                "Delete existing rows first?"
            };
            let description = format!(
                "Rows already in the {tables} you selected are deleted from {target} before the \
                 copy starts. They do not come back if the copy fails or is stopped."
            );
            super::confirm_write(
                window,
                cx,
                title.into(),
                description,
                "Delete and copy",
                run,
            );
        } else {
            let description = format!("This writes the rows of {tables} into {target}.");
            super::confirm_production(window, cx, production, description, run);
        }
    }

    fn start_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (options, endpoint, database) = match self.options(cx) {
            Ok(o) => o,
            Err(e) => return self.fail(e, cx),
        };
        let (open_source, open_target) = self.openers(cx, endpoint, database);
        let state = MultiRun::default();
        self.run = Some(state.clone());
        self.started = Some(Instant::now());
        self.status = Status::Copying;
        self.show_log = false;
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
        let task_state = state.clone();
        self._task =
            Some(cx.spawn_in(window, async move |this, cx| {
                let result =
                    runtime::run(multi::run(open_source, open_target, options, task_state)).await;
                this.update(cx, |this, cx| {
                let secs = this.started.map_or(0.0, |s| s.elapsed().as_secs_f64());
                let stopped = state.cancel.load(Ordering::Relaxed);
                this.status = match result {
                    Ok(()) => {
                        let tables = state.tables.lock().unwrap();
                        let ok = tables.iter().filter(|t| t.ok()).count();
                        let rows: u64 = tables.iter().filter_map(|t| t.verified).sum();
                        if ok == tables.len() {
                            Status::Info(format!(
                                "Copied {} ({} rows) in {secs:.1} s. Row counts match the source.",
                                plural(ok, "table"),
                                group_digits(rows),
                            ))
                        } else {
                            this.show_log = !stopped;
                            Status::Error(format!(
                                "{} {ok} of {} copied.",
                                if stopped { "Stopped." } else { "Some tables were not copied." },
                                plural(tables.len(), "table"),
                            ))
                        }
                    }
                    Err(Error::Cancelled) => Status::Error("Stopped.".into()),
                    Err(e) => Status::Error(format!("Could not copy: {e}")),
                };
                cx.notify();
            })
            .ok();
            }));
    }

    fn current_preset(&self, cx: &App) -> TransferPreset {
        let target = self
            .target
            .select
            .read(cx)
            .selected_value()
            .map(endpoint_key)
            .unwrap_or_else(|| "current".into());
        let text = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        TransferPreset {
            source_database: self.text(&self.database, cx),
            source_schema: self.text(&self.schema, cx),
            tables: self.selected(),
            target,
            target_database: text(&self.target.database),
            target_schema: text(&self.target.schema),
            create_missing: self.create,
            truncate: self.truncate,
            foreign_keys: self.foreign_keys,
            parallel: self.text(&self.parallel, cx).parse().unwrap_or(1),
            batch_size: self.text(&self.batch, cx).parse().unwrap_or(1000),
        }
    }

    fn save_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.text(&self.preset_name, cx);
        let preset = self.current_preset(cx);
        match presets::save(presets::TRANSFER, &name, &preset) {
            Ok(_) => {
                window.close_dialog(cx);
                notify(window, cx, format!("Saved preset “{name}”"), false);
            }
            Err(e) => notify(window, cx, e, true),
        }
    }

    fn ask_preset_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        tool_ui::ask_preset_name(
            &self.preset_name,
            "Keeps the source, target, tables and options. Passwords are not saved in it.",
            move |window, cx| {
                this.update(cx, |this, cx| this.save_preset(window, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    fn load_preset(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let p: TransferPreset = match presets::load(presets::TRANSFER, &name) {
            Ok(p) => p,
            Err(e) => return self.fail(e, cx),
        };
        let set =
            |input: &Entity<InputState>, v: String, window: &mut Window, cx: &mut Context<Self>| {
                input.update(cx, |i, cx| i.set_value(v, window, cx));
            };
        set(&self.database, p.source_database, window, cx);
        set(&self.schema, p.source_schema, window, cx);
        set(&self.target.database, p.target_database, window, cx);
        set(&self.target.schema, p.target_schema, window, cx);
        set(&self.batch, p.batch_size.max(1).to_string(), window, cx);
        set(&self.parallel, p.parallel.max(1).to_string(), window, cx);
        set(&self.preset_name, name, window, cx);
        let choices = endpoint_choices(false);
        match choices
            .iter()
            .position(|c| endpoint_key(&c.value) == p.target)
        {
            Some(ix) => self.target.select.update(cx, |s, cx| {
                s.set_selected_index(Some(IndexPath::new(ix)), window, cx)
            }),
            None => {
                return self.fail(
                    format!(
                        "The preset's target ({}) is not available (connection removed or URL not set).",
                        p.target
                    ),
                    cx,
                );
            }
        }
        self.create = p.create_missing;
        self.truncate = p.truncate;
        self.foreign_keys = p.foreign_keys;
        self.run = None;
        self.changed(cx);
        self.load_tables(Some(p.tables), cx);
    }
}

impl TransferPanel {
    fn render_sides(&self, cx: &App) -> impl IntoElement {
        let source = tool_ui::side("Copy from", Some(self.ctx.source.environment), cx)
            .child(tool_ui::fixed_connection(
                self.ctx.source.display_name(),
                cx,
            ))
            .children(tool_ui::place_fields(
                Some(self.ctx.kind()),
                pick::dropdown(
                    "tr-db-pick",
                    &self.database,
                    130.,
                    "Pick a database",
                    pick::databases(&self.ctx),
                    cx,
                ),
                pick::dropdown(
                    "tr-schema-pick",
                    &self.schema,
                    120.,
                    "Pick a schema",
                    pick::schemas(&self.ctx, Some(self.database.clone())),
                    cx,
                ),
                None,
                cx,
            ));
        tool_ui::sides(source, self.target.side("Copy to", cx), cx)
    }

    fn render_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_2()
            .child(
                tool_ui::options()
                    .child(
                        tool_ui::check("tr-create", "Create missing tables", self.create).on_click(
                            cx.listener(|this, v: &bool, _, cx| {
                                this.create = *v;
                                this.changed(cx);
                            }),
                        ),
                    )
                    .child(
                        // Foreign keys are only added to tables this run creates.
                        tool_ui::check(
                            "tr-fks",
                            "Copy foreign keys",
                            self.foreign_keys && self.create,
                        )
                        .disabled(!self.create)
                        .pointer_if(self.create)
                        .on_click(cx.listener(|this, v: &bool, _, cx| {
                            this.foreign_keys = *v;
                            this.changed(cx);
                        })),
                    )
                    .child(
                        tool_ui::check("tr-truncate", "Delete existing rows first", self.truncate)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.truncate = *v;
                                this.changed(cx);
                            })),
                    ),
            )
            .when(self.more_options, |this| {
                this.child(
                    tool_ui::options()
                        .child(tool_ui::field(
                            "Tables copied at once",
                            pick::dropdown(
                                "tr-parallel-pick",
                                &self.parallel,
                                160.,
                                "More is faster, and heavier on both servers",
                                pick::fixed(pick::PARALLEL),
                                cx,
                            ),
                            cx,
                        ))
                        .child(tool_ui::field(
                            "Rows per batch",
                            pick::dropdown(
                                "tr-batch-pick",
                                &self.batch,
                                160.,
                                "Rows sent in one INSERT",
                                pick::fixed(pick::BATCH_SIZES),
                                cx,
                            ),
                            cx,
                        )),
                )
            })
    }

    fn render_presets(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (load, save) = (cx.entity().downgrade(), cx.entity().downgrade());
        tool_ui::presets_menu(
            "tr-presets",
            self.busy(),
            || presets::list(presets::TRANSFER),
            move |name, window, cx| {
                load.update(cx, |this, cx| this.load_preset(name, window, cx))
                    .ok();
            },
            move |window, cx| {
                save.update(cx, |this, cx| this.ask_preset_name(window, cx))
                    .ok();
            },
        )
    }

    fn render_tables(&self, statuses: &[TableStatus], cx: &mut Context<Self>) -> Div {
        let _theme = cx.theme().clone();
        let filter = self.text(&self.filter, cx);
        let shown: Vec<usize> = (0..self.tables.len())
            .filter(|&i| matches_filter(&self.tables[i].0, &filter))
            .collect();
        let selected = self.tables.iter().filter(|(_, on)| *on).count();
        let shown_on = shown.iter().filter(|&&i| self.tables[i].1).count();
        let all = !shown.is_empty() && shown_on == shown.len();
        let ran = !statuses.is_empty();
        let to_toggle = shown.clone();
        let rows = shown.iter().map(|&i| {
            let (name, on) = &self.tables[i];
            let st = statuses.iter().find(|s| &s.name == name).map(describe);
            tool_ui::list_row(cx)
                .child(
                    div().flex_1().min_w_0().child(
                        Checkbox::new(("tr-table", i))
                            .cursor_pointer()
                            .small()
                            .label(name.clone())
                            .checked(*on)
                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                if let Some(t) = this.tables.get_mut(i) {
                                    t.1 = *v;
                                }
                                this.changed(cx);
                            })),
                    ),
                )
                .when(ran, |row| {
                    let (count, text, t) =
                        st.unwrap_or((String::new(), String::new(), Tone::Muted));
                    // Errors are long: the cell truncates, the tooltip shows all.
                    let tip = SharedString::from(text.clone());
                    row.child(
                        div()
                            .w(px(150.))
                            .flex_none()
                            .text_xs()
                            .text_right()
                            .truncate()
                            .child(count),
                    )
                    .child(
                        div()
                            .id(("tr-state", i))
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .truncate()
                            .text_color(t.color(cx))
                            .when(!tip.is_empty(), |this| {
                                this.tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                        .build(window, cx)
                                })
                            })
                            .child(text),
                    )
                })
        });
        let empty: Option<(String, Tone)> = if let Some(e) = &self.load_error {
            Some((format!("Cannot read the tables: {e}"), Tone::Bad))
        } else if self.loading && self.tables.is_empty() {
            Some(("Reading the tables…".into(), Tone::Muted))
        } else if self.tables.is_empty() {
            Some((
                "There are no tables here. Pick another database or schema to copy from.".into(),
                Tone::Muted,
            ))
        } else if shown.is_empty() {
            Some((format!("No table matches “{filter}”."), Tone::Muted))
        } else {
            None
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Checkbox::new("tr-all")
                            .cursor_pointer()
                            .small()
                            .label(format!(
                                "{selected} of {} tables selected",
                                self.tables.len()
                            ))
                            .checked(all)
                            .indeterminate(!all && shown_on > 0)
                            .disabled(shown.is_empty())
                            .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                for &i in &to_toggle {
                                    if let Some(t) = this.tables.get_mut(i) {
                                        t.1 = !all;
                                    }
                                }
                                this.changed(cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(200.))
                            .child(Input::new(&self.filter).small().cleanable(true)),
                    )
                    .child(
                        Button::new("tr-reload")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(crate::icons::REFRESH)
                            .tooltip("Read the tables again")
                            .disabled(self.loading)
                            .pointer_if(!self.loading)
                            .on_click(cx.listener(|this, _, _, cx| {
                                // Keep the ticks, unless there was nothing to tick.
                                let keep = (!this.tables.is_empty()).then(|| this.selected());
                                this.load_tables(keep, cx);
                            })),
                    ),
            )
            .child(
                tool_ui::list_box("tr-tables", cx)
                    .child(v_flex().children(rows))
                    .children(empty.map(|(text, tone)| tool_ui::list_note(text, tone, cx))),
            )
    }

    fn render_preview(&self, stale: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let can_refresh = !self.busy() && self.missing(cx).is_none();
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .h(px(24.))
                    .child(tool_ui::heading("SQL preview"))
                    .when(stale, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(theme.warning)
                                .child("Out of date"),
                        )
                        .child(
                            Button::new("tr-preview-again")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .icon(crate::icons::REFRESH)
                                .label("Refresh")
                                .disabled(!can_refresh)
                                .pointer_if(can_refresh)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.preview(window, cx)),
                                ),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("tr-preview-close")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close the preview")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(Editor::new(&self.ddl).readonly(true).h_full()),
            )
    }

    /// What happens next (or happened last), and the buttons for it.
    fn render_footer(&self, statuses: &[TableStatus], cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected().len();
        let missing = self.missing(cx);
        let copying = matches!(self.status, Status::Copying);
        let ready = !self.busy() && missing.is_none();
        let (text, tone) = match &self.status {
            Status::Previewing => (
                "Reading the source tables and the target…".to_string(),
                Tone::Muted,
            ),
            Status::Copying => {
                let done = statuses
                    .iter()
                    .filter(|s| {
                        !matches!(
                            s.state,
                            TableState::Pending | TableState::Creating | TableState::Copying
                        )
                    })
                    .count();
                let rows: u64 = statuses
                    .iter()
                    .map(|s| s.rows.load(Ordering::Relaxed))
                    .sum();
                (
                    format!(
                        "{done} of {} done · {} rows · {:.0} s",
                        plural(statuses.len().max(selected), "table"),
                        group_digits(rows),
                        self.started.map_or(0.0, |t| t.elapsed().as_secs_f64())
                    ),
                    Tone::Normal,
                )
            }
            Status::Info(s) => (s.clone(), Tone::Good),
            Status::Error(s) => (s.clone(), Tone::Bad),
            Status::Idle => match missing {
                Some(m) => (m.to_string(), Tone::Muted),
                None => (
                    format!(
                        "{} from {} to {}{}",
                        plural(selected, "table"),
                        self.ctx.source.display_name(),
                        self.target.name(cx).unwrap_or_default(),
                        if self.truncate {
                            ". Existing rows in them are deleted first."
                        } else {
                            ". Rows are added to tables that already exist."
                        }
                    ),
                    if self.truncate {
                        Tone::Warn
                    } else {
                        Tone::Muted
                    },
                ),
            },
        };
        // Tables weigh the same: their row counts are only known one by one.
        let percent = {
            let sum: f32 = statuses
                .iter()
                .map(|s| match (&s.state, s.source_rows) {
                    (TableState::Pending | TableState::Creating, _) => 0.,
                    (TableState::Copying, Some(total)) if total > 0 => {
                        (s.rows.load(Ordering::Relaxed) as f32 / total as f32).min(1.)
                    }
                    (TableState::Copying, _) => 0.,
                    _ => 1.,
                })
                .sum();
            100. * sum / statuses.len().max(1) as f32
        };
        let has_log = self
            .run
            .as_ref()
            .is_some_and(|r| !r.log.lock().unwrap().is_empty());
        let stopping = self
            .run
            .as_ref()
            .is_some_and(|r| r.cancel.load(Ordering::Relaxed));
        tool_ui::footer(cx)
            .when(copying, |this| {
                this.child(Progress::new("tr-progress").value(percent))
            })
            .child(
                tool_ui::status_row(text, tone, cx)
                    .when(has_log, |this| {
                        this.child(
                            Button::new("tr-log-toggle")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label(if self.show_log {
                                    "Hide log"
                                } else {
                                    "Show log"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_log = !this.show_log;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(copying, |this| {
                        this.child(
                            tool_ui::stop_button("tr-stop", stopping).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if let Some(r) = &this.run {
                                        r.cancel.store(true, Ordering::Relaxed);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when(!copying, |this| {
                        this.child(
                            Button::new("tr-preview")
                                .cursor_pointer()
                                .small()
                                .icon(crate::icons::PREVIEW)
                                .label("Preview SQL")
                                .disabled(!ready)
                                .pointer_if(ready)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.preview(window, cx)),
                                ),
                        )
                        .child(
                            Button::new("tr-run")
                                .cursor_pointer()
                                .small()
                                .primary()
                                .icon(crate::icons::TRANSFER)
                                .label(if selected == 0 {
                                    "Copy tables".to_string()
                                } else {
                                    format!("Copy {}", plural(selected, "table"))
                                })
                                .disabled(!ready)
                                .pointer_if(ready)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.start(window, cx)),
                                ),
                        )
                    }),
            )
    }
}

impl Render for TransferPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let statuses = self
            .run
            .as_ref()
            .map(|r| r.tables.lock().unwrap().clone())
            .unwrap_or_default();
        let log = self
            .run
            .as_ref()
            .filter(|_| self.show_log)
            .map(|r| r.log.lock().unwrap().join("\n"))
            .filter(|l| !l.is_empty());
        let footer = self.render_footer(&statuses, cx).into_any_element();
        tool_ui::page(
            tool_ui::content()
                .child(
                    h_flex()
                        .child(tool_ui::heading("Copy tables to another database").flex_1())
                        .child(
                            tool_ui::more_options("tr-more", self.more_options).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.more_options = !this.more_options;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(self.render_presets(cx)),
                )
                .child(self.render_sides(cx))
                .child(self.render_options(cx))
                .child(
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_4()
                        .items_stretch()
                        .child(self.render_tables(&statuses, cx))
                        .children(self.preview.map(|stale| self.render_preview(stale, cx))),
                )
                .children(log.map(|log| {
                    div()
                        .id("tr-log")
                        .h(px(110.))
                        .flex_none()
                        .overflow_y_scroll()
                        .p_2()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(log)
                })),
            footer,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    use super::{TableState, TableStatus, Tone, describe, with_selection};

    fn status(state: TableState, source: Option<u64>, verified: Option<u64>) -> TableStatus {
        TableStatus {
            name: "orders".into(),
            state,
            created: false,
            source_rows: source,
            written: None,
            verified,
            rows: Arc::new(AtomicU64::new(1200)),
        }
    }

    #[test]
    fn a_table_says_what_is_happening_to_it() {
        let (rows, _, tone) = describe(&status(TableState::Copying, Some(50_000), None));
        assert_eq!((rows.as_str(), tone), ("1,200 / 50,000", Tone::Normal));
        let (rows, text, tone) = describe(&status(TableState::Done, Some(1200), Some(1200)));
        assert_eq!((rows.as_str(), tone), ("1,200", Tone::Good));
        assert_eq!(text, "Copied, row count checked");
        // Finished, but not every row arrived: never shown as a success.
        let (_, text, tone) = describe(&status(TableState::Done, Some(1200), Some(1199)));
        assert_eq!(tone, Tone::Bad);
        assert_eq!(text, "Row counts differ: 1,200 in the source, 1,199 copied");
        let (_, text, tone) = describe(&status(TableState::Failed("no".into()), None, None));
        assert_eq!((text.as_str(), tone), ("Failed: no", Tone::Bad));
    }

    #[test]
    fn a_new_list_selects_everything_or_what_was_kept() {
        let names = || vec!["a".to_string(), "b".to_string()];
        let on = |v: Vec<(String, bool)>| v.into_iter().map(|t| t.1).collect::<Vec<_>>();
        assert_eq!(on(with_selection(names(), None)), [true, true]);
        assert_eq!(
            on(with_selection(names(), Some(&["b".into()]))),
            [false, true]
        );
        assert_eq!(on(with_selection(names(), Some(&[]))), [false, false]);
    }
}

/// The tool used as a person would: pick a target, preview, copy.
#[cfg(test)]
mod ui_tests {
    use std::time::{Duration, Instant};

    use gpui_kit::component::select::SelectEvent;
    use gpui_kit::component::{IndexPath, Root, WindowExt as _};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};
    use rowlens_core::ConnectionConfig;

    use super::super::endpoint::{EndpointId, endpoint_choices};
    use super::{Status, TransferPanel};
    use crate::connections::{Connections, Source};
    use crate::databases::Databases;
    use crate::tools::ToolContext;

    struct Tool {
        handle: WindowHandle<Root>,
        panel: Entity<TransferPanel>,
    }

    impl Tool {
        fn frame(&self, cx: &mut TestAppContext) {
            cx.executor().advance_clock(Duration::from_millis(300));
            cx.run_until_parked();
            cx.update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
        }

        /// Database work finishes on other threads.
        fn wait(&self, cx: &mut TestAppContext, what: &str, done: impl Fn(&TransferPanel) -> bool) {
            let start = Instant::now();
            loop {
                self.frame(cx);
                if cx.read_entity(&self.panel, |p, _| done(p)) {
                    return;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "timed out: {what}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn click(&self, cx: &mut TestAppContext, id: &'static str) {
            cx.update_window(self.handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
            self.frame(cx);
        }

        fn missing(&self, cx: &mut TestAppContext) -> Option<&'static str> {
            cx.read_entity(&self.panel, |p, cx| p.missing(cx))
        }
    }

    fn config(dir: &std::path::Path, name: &str) -> ConnectionConfig {
        let path = dir.join(name);
        let mut config =
            ConnectionConfig::from_url(&format!("sqlite://{}", path.display())).unwrap();
        config.name = name.to_owned();
        config
    }

    fn on_runtime<T: Send + 'static>(
        work: impl Future<Output = rowlens_core::Result<T>> + Send + 'static,
    ) -> T {
        futures::executor::block_on(crate::runtime::run(work)).unwrap()
    }

    fn database(
        dir: &std::path::Path,
        name: &str,
        sql: &'static [&'static str],
    ) -> ConnectionConfig {
        std::fs::File::create(dir.join(name)).unwrap();
        let config = config(dir, name);
        let opened = config.clone();
        on_runtime(async move {
            let conn = rowlens_drivers::connect(&opened, None).await?;
            for s in sql {
                super::super::query(&*conn, s).await?;
            }
            Ok(())
        });
        config
    }

    fn rows(dir: &std::path::Path, name: &str, table: &str) -> String {
        let config = config(dir, name);
        let sql = format!("SELECT COUNT(*) FROM {table}");
        on_runtime(async move {
            let conn = rowlens_drivers::connect(&config, None).await?;
            let rows = super::super::query(&*conn, &sql).await?;
            Ok(rows[0][0].display().into_owned())
        })
    }

    #[gpui_kit::test]
    fn tables_are_copied_step_by_step(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        crate::test_support::isolate_config_dir();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);

        let dir = std::env::temp_dir().join(format!("rowlens-transfer-ui-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let from = database(
            &dir,
            "from.db",
            &[
                "CREATE TABLE a (id INTEGER PRIMARY KEY)",
                "INSERT INTO a VALUES (1), (2), (3)",
                "CREATE TABLE b (id INTEGER PRIMARY KEY)",
                "INSERT INTO b VALUES (1)",
            ],
        );
        let to = database(
            &dir,
            "to.db",
            &[
                "CREATE TABLE a (id INTEGER PRIMARY KEY)",
                "INSERT INTO a VALUES (100)",
            ],
        );
        let store = cx.update(|cx| cx.new(|_| Connections::load()));
        let target_id = store
            .update(cx, |c, cx| c.save(to, cx))
            .expect("save the target");

        let opened = futures::executor::block_on(Source::establish(from, true)).unwrap();
        let databases = cx.update(|cx| cx.new(Databases::new));
        databases.update(cx, |d, cx| {
            d.set_source(Some((opened.source.clone(), opened.conn.clone())), cx)
        });
        let ctx = ToolContext {
            source: opened.source.clone(),
            databases,
        };
        let (handle, panel) = cx.update(|cx| {
            let options = gpui_kit::WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: Default::default(),
                    size: size(px(1000.), px(700.)),
                })),
                ..Default::default()
            };
            let (window, view) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| TransferPanel::new(ctx, window, cx))
            })
            .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        });
        let tool = Tool { handle, panel };

        // The tables are listed without asking, and the copy cannot start
        // onto the source itself.
        tool.wait(cx, "the table list", |p| !p.loading);
        assert_eq!(cx.read_entity(&tool.panel, |p, _| p.selected()), ["a", "b"]);
        assert!(tool.missing(cx).unwrap().contains("where to copy to"));
        tool.click(cx, "tr-run");
        assert!(cx.read_entity(&tool.panel, |p, _| p.run.is_none()));

        // Pick the saved connection.
        cx.update_window(handle.into(), |_, window, cx| {
            let id = EndpointId::Saved(target_id.clone());
            let ix = endpoint_choices(false)
                .iter()
                .position(|c| c.value == id)
                .expect("the saved connection is offered");
            let select = tool.panel.read(cx).target.select.clone();
            select.update(cx, |s, cx| {
                s.set_selected_index(Some(IndexPath::new(ix)), window, cx);
                cx.emit(SelectEvent::Confirm(Some(id)));
            });
        })
        .unwrap();
        tool.frame(cx);
        assert_eq!(tool.missing(cx), None);

        // Preview: changing the setup afterwards marks it out of date.
        tool.click(cx, "tr-preview");
        tool.wait(cx, "the preview", |p| p.preview == Some(false));
        let sql = cx.read_entity(&tool.panel, |p, cx| p.ddl.read(cx).value().to_string());
        assert!(
            sql.contains("CREATE TABLE") && !sql.contains("DELETE"),
            "{sql}"
        );
        tool.click(cx, "tr-truncate");
        assert_eq!(cx.read_entity(&tool.panel, |p, _| p.preview), Some(true));

        // Deleting rows is asked about first, on any connection.
        tool.click(cx, "tr-run");
        cx.update_window(handle.into(), |_, window, cx| {
            assert!(window.has_active_dialog(cx), "asks before deleting rows");
        })
        .unwrap();
        assert!(cx.read_entity(&tool.panel, |p, _| p.run.is_none()));
        assert_eq!(rows(&dir, "to.db", "a"), "1", "nothing touched yet");
        tool.click(cx, "ok");
        tool.wait(cx, "the copy", |p| p.run.is_some() && !p.busy());
        cx.read_entity(&tool.panel, |p, _| match &p.status {
            Status::Info(s) => assert!(s.starts_with("Copied 2 tables (4 rows)"), "{s}"),
            Status::Error(e) => panic!("{e}"),
            _ => panic!("no result shown"),
        });
        assert_eq!(rows(&dir, "to.db", "a"), "3");
        assert_eq!(rows(&dir, "to.db", "b"), "1");

        store
            .update(cx, |c, cx| c.remove(&target_id, cx))
            .expect("clean up");
        std::fs::remove_dir_all(&dir).ok();
    }
}
