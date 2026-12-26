//! Server Dashboard tool tab replacing the
//! legacy Server Monitor.
//!
//! Features:
//! - Summary KPI strip (Version, Uptime, Connections, Cache Hit Ratio, TPS)
//! - 4 real-time time-series charts (Server Sessions, Transactions/s,
//!   Tuples In/Out, Block I/O)
//! - Tabbed Server Activity panel: Sessions (with blocking tree + Cancel/Kill),
//!   Locks, Prepared Transactions, and Server Configuration.

use crate::pointer::PointerExt as _;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Selectable as _, Sizable as _, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::{Connection, DriverKind, QueryEvent, Value};
use rowlens_drivers::admin::{
    BlockingRow, ProcessInfo, blocking_pairs_sql, blocking_tree, kill_connection_sql,
    kill_query_sql, parse_process_id,
};
use rowlens_drivers::dashboard::{
    LockInfo, MetricsHistory, MetricsSnapshot, PreparedXactInfo, ServerSetting, apply_mysql_status,
    apply_pg_session_counts, configuration_sql, format_rate, format_uptime, is_active_state,
    list_processes_sql_for, locks_sql_for, mysql_global_status_sql, prepared_xacts_sql_for,
    server_stats_sql_for, session_counts_sql_for, sqlserver_counters_sql,
};

use crate::connection_manager::Choice;

use crate::tools::{ToolContext, ToolEvent};

const AUTO_REFRESH: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivityTab {
    Sessions,
    Locks,
    PreparedXacts,
    Configuration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionFilter {
    All,
    ActiveOnly,
    BlockingOnly,
}

pub struct DashboardPanel {
    ctx: ToolContext,
    database: Option<String>,
    db_select: Entity<SelectState<SearchableVec<Choice<String>>>>,
    history: MetricsHistory,

    // Sessions
    processes: Vec<ProcessInfo>,
    tree: Vec<BlockingRow>,
    session_filter: SessionFilter,
    blocking_note: Option<String>,

    // Locks, Prepared Xacts, Configuration
    locks: Vec<LockInfo>,
    locks_note: Option<String>,
    prepared_xacts: Vec<PreparedXactInfo>,
    prepared_note: Option<String>,
    settings: Vec<ServerSetting>,
    settings_loaded: bool,
    settings_note: Option<String>,
    /// Bumped when the scope (database) changes: a refresh started for an
    /// older scope is discarded so its counters never mix with the new ones.
    generation: u64,

    // UI state
    active_tab: ActivityTab,
    show_charts: bool,
    filter_input: Entity<InputState>,
    filter_text: String,
    loading: bool,
    manual_loading: bool,
    error: Option<String>,

    session: Option<Arc<dyn Connection>>,
    auto_refresh: bool,
    _auto: Option<Task<()>>,
    _task: Option<Task<()>>,
    /// A running Cancel / Kill: kept apart from the refresh task so neither
    /// drops the other.
    _kill_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ToolEvent> for DashboardPanel {}

impl DashboardPanel {
    pub fn new(
        ctx: ToolContext,
        database: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut db_choices = vec![Choice::new(String::new(), "All Databases".to_owned())];
        let mut names: Vec<String> = ctx.databases.read(cx).names().to_vec();
        if let Some(ref db) = database
            && !db.is_empty()
            && !names.iter().any(|n| n == db)
        {
            names.push(db.clone());
        }
        for name in names {
            db_choices.push(Choice::new(name.clone(), name));
        }
        let selected_ix = database
            .as_deref()
            .filter(|d| !d.is_empty())
            .and_then(|d| db_choices.iter().position(|c| c.value == d))
            .unwrap_or(0);
        let db_select = cx.new(|cx| {
            SelectState::new(db_choices, Some(IndexPath::new(selected_ix)), window, cx)
                .searchable(true)
        });

        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter activity…"));
        let sub_filter =
            crate::live_input::on_text_change(&filter_input, window, cx, |this, input, _, cx| {
                this.filter_text = input.read(cx).value().to_string();
                cx.notify();
            });
        let sub_db = cx.subscribe_in(
            &db_select,
            window,
            |this, sel, ev: &SelectEvent<SearchableVec<Choice<String>>>, window, cx| {
                let SelectEvent::Confirm(_) = ev;
                let val = sel.read(cx).selected_value().cloned().unwrap_or_default();
                let next_db = (!val.is_empty()).then_some(val);
                if this.database != next_db {
                    this.database = next_db.clone();
                    this.history.clear();
                    this.processes.clear();
                    this.tree.clear();
                    this.locks.clear();
                    this.prepared_xacts.clear();
                    let title = match &next_db {
                        Some(db) => format!("Dashboard · {db}"),
                        None => "Dashboard".to_owned(),
                    };
                    cx.emit(ToolEvent::TitleChanged(title.into()));
                    // Drop a refresh still running for the old scope.
                    this.generation += 1;
                    this._task = None;
                    this.loading = false;
                    this.manual_loading = false;
                    this.refresh(false, false, window, cx);
                }
            },
        );

        let mut this = Self {
            ctx,
            database,
            db_select,
            history: MetricsHistory::default(),
            processes: Vec::new(),
            tree: Vec::new(),
            session_filter: SessionFilter::All,
            blocking_note: None,
            locks: Vec::new(),
            locks_note: None,
            prepared_xacts: Vec::new(),
            prepared_note: None,
            settings: Vec::new(),
            settings_loaded: false,
            settings_note: None,
            generation: 0,
            active_tab: ActivityTab::Sessions,
            show_charts: true,
            filter_input,
            filter_text: String::new(),
            loading: false,
            manual_loading: false,
            error: None,
            session: None,
            auto_refresh: true,
            _auto: None,
            _task: None,
            _kill_task: None,
            _subs: vec![sub_filter, sub_db],
        };
        this.refresh(false, false, window, cx);
        this.set_auto_refresh(true, window, cx);
        this
    }

    fn refresh(
        &mut self,
        force_settings: bool,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading {
            return;
        }
        self.loading = true;
        if manual {
            self.manual_loading = true;
            self.error = None;
            cx.notify();
        }

        let ctx = self.ctx.clone();
        let kind = ctx.kind();
        let database = self.database.clone();
        let session = self.session.clone();
        let active_tab = self.active_tab;
        let generation = self.generation;
        let need_settings =
            force_settings || (active_tab == ActivityTab::Configuration && !self.settings_loaded);

        let task = crate::runtime::run(async move {
            let conn = match session {
                Some(c) => c,
                None => ctx.open(None).await?,
            };
            let db = database.as_deref();

            // 1. Collect metrics snapshot
            let snap = collect_metrics(conn.as_ref(), kind, db).await?;

            // 2. Collect sessions & blocking pairs
            let (processes, pairs, blocking_note) =
                collect_sessions(conn.as_ref(), kind, db).await?;

            // 3-4. Locks and prepared transactions (cheap, capped at 200 rows):
            // always collected so the tab counts are never stale.
            let locks_res = Some(collect_locks(conn.as_ref(), kind, db).await);
            let prep_res = Some(collect_prepared_xacts(conn.as_ref(), kind, db).await);

            // 5. Collect configuration if needed
            let cfg_res = if need_settings {
                Some(collect_settings(conn.as_ref(), kind).await)
            } else {
                None
            };

            Ok((
                conn,
                snap,
                processes,
                pairs,
                blocking_note,
                locks_res,
                prep_res,
                cfg_res,
            ))
        });

        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, _, cx| {
                if this.generation != generation {
                    return; // started for a scope the user has since left
                }
                this.loading = false;
                this.manual_loading = false;
                this._task = None;
                match result {
                    Ok((conn, snap, list, pairs, blocking_note, locks_res, prep_res, cfg_res)) => {
                        this.session = Some(conn);
                        this.history.push(snap);
                        this.blocking_note = blocking_note;
                        this.tree = blocking_tree(&list, &pairs);
                        this.processes = list;

                        if let Some((locks, note)) = locks_res {
                            this.locks = locks;
                            this.locks_note = note;
                        }
                        if let Some((xacts, note)) = prep_res {
                            this.prepared_xacts = xacts;
                            this.prepared_note = note;
                        }
                        match cfg_res {
                            Some(Ok(settings)) => {
                                this.settings = settings;
                                this.settings_loaded = true;
                                this.settings_note = None;
                            }
                            // Not marked loaded: opening the tab again retries.
                            Some(Err(note)) => this.settings_note = Some(note),
                            None => {}
                        }
                        this.error = None;
                    }
                    Err(e) => {
                        this.session = None;
                        this.error = Some(e.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn set_tab(&mut self, tab: ActivityTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab == tab {
            return;
        }
        self.active_tab = tab;
        cx.notify();
        if tab != ActivityTab::Configuration || !self.settings_loaded {
            self.refresh(false, false, window, cx);
        }
    }

    fn set_auto_refresh(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.auto_refresh = on;
        self._auto = on.then(|| {
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(AUTO_REFRESH).await;
                    let alive = this
                        .update_in(cx, |this, window, cx| {
                            this.refresh(false, false, window, cx)
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
            })
        });
        cx.notify();
    }

    fn confirm_kill(
        &mut self,
        what: &'static str,
        process: &ProcessInfo,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let detail = format!(
            "{} — session {} ({}{}).\n\n{}\n\nSQL: {sql}",
            what,
            process.id,
            process.user,
            process
                .db
                .as_deref()
                .map(|d| format!(" @ {d}"))
                .unwrap_or_default(),
            process.info.chars().take(200).collect::<String>(),
        );
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            let sql = sql.clone();
            alert
                .ok_variant(ButtonVariant::Danger)
                .title(format!("{what}?"))
                .description(detail.clone())
                .show_cancel(true)
                .ok_text(what)
                .on_ok(move |_, window, cx| {
                    let sql = sql.clone();
                    this.update(cx, |p, cx| p.run_kill(sql, window, cx)).ok();
                    true
                })
        });
    }

    fn run_kill(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.ctx.source.read_only {
            self.error = Some("The connection is read-only: sessions cannot be cancelled.".into());
            cx.notify();
            return;
        }
        let ctx = self.ctx.clone();
        let session = self.session.clone();
        let task = crate::runtime::run(async move {
            let conn = match session {
                Some(c) => c,
                None => ctx.open(None).await?,
            };
            let mut stream = conn.execute(&sql, 10).await?;
            while let Some(ev) = stream.next().await {
                ev?;
            }
            Ok(())
        });
        self._kill_task = Some(cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            this.update_in(cx, |this, window, cx| {
                this._kill_task = None;
                match res {
                    Ok(()) => this.refresh(false, false, window, cx),
                    Err(e) => {
                        this.error = Some(e.to_string());
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn val_str(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn val_u64(v: &Value) -> u64 {
    match v {
        Value::Int(n) => (*n).max(0) as u64,
        Value::Float(f) => (*f).max(0.0) as u64,
        other => other.to_string().trim().parse::<u64>().unwrap_or(0),
    }
}

fn val_bool(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Int(n) => *n != 0,
        other => {
            let s = other.to_string().trim().to_ascii_lowercase();
            s == "true" || s == "t" || s == "1"
        }
    }
}

async fn run_rows(
    conn: &dyn Connection,
    sql: &str,
    limit: usize,
) -> rowlens_core::Result<(Vec<String>, Vec<Vec<Value>>)> {
    let mut stream = conn.execute(sql, limit).await?;
    let mut cols = Vec::new();
    let mut rows = Vec::new();
    while let Some(ev) = stream.next().await {
        match ev? {
            QueryEvent::Columns(c) => {
                cols = c
                    .into_iter()
                    .map(|col| col.name.to_ascii_lowercase())
                    .collect();
            }
            QueryEvent::Rows(batch) => rows.extend(batch),
            QueryEvent::Done { .. } => {}
        }
    }
    Ok((cols, rows))
}

fn col_at<'a>(cols: &[String], row: &'a [Value], names: &[&str]) -> Option<&'a Value> {
    for name in names {
        if let Some(ix) = cols.iter().position(|c| c == name) {
            return row.get(ix);
        }
    }
    None
}

async fn collect_metrics(
    conn: &dyn Connection,
    kind: DriverKind,
    database: Option<&str>,
) -> rowlens_core::Result<MetricsSnapshot> {
    let mut snap = MetricsSnapshot {
        timestamp_ms: now_ms(),
        ..MetricsSnapshot::default()
    };

    let stats_sql = server_stats_sql_for(kind, database);
    let (cols, rows) = run_rows(conn, &stats_sql, 10).await?;
    if let Some(row) = rows.first() {
        snap.version = col_at(&cols, row, &["version"])
            .map(val_str)
            .unwrap_or_default();
        if kind == DriverKind::Sqlite && !snap.version.is_empty() {
            snap.version = format!("SQLite {}", snap.version);
        }
        snap.uptime_sec = col_at(&cols, row, &["uptime_sec"])
            .map(val_u64)
            .unwrap_or(0);
        snap.max_connections = col_at(&cols, row, &["max_connections"])
            .map(val_u64)
            .unwrap_or(0);

        if kind == DriverKind::Postgres {
            snap.xact_commit = col_at(&cols, row, &["xact_commit"])
                .map(val_u64)
                .unwrap_or(0);
            snap.xact_rollback = col_at(&cols, row, &["xact_rollback"])
                .map(val_u64)
                .unwrap_or(0);
            snap.blks_read = col_at(&cols, row, &["blks_read"]).map(val_u64).unwrap_or(0);
            snap.blks_hit = col_at(&cols, row, &["blks_hit"]).map(val_u64).unwrap_or(0);
            snap.tup_returned = col_at(&cols, row, &["tup_returned"])
                .map(val_u64)
                .unwrap_or(0);
            snap.tup_fetched = col_at(&cols, row, &["tup_fetched"])
                .map(val_u64)
                .unwrap_or(0);
            snap.tup_inserted = col_at(&cols, row, &["tup_inserted"])
                .map(val_u64)
                .unwrap_or(0);
            snap.tup_updated = col_at(&cols, row, &["tup_updated"])
                .map(val_u64)
                .unwrap_or(0);
            snap.tup_deleted = col_at(&cols, row, &["tup_deleted"])
                .map(val_u64)
                .unwrap_or(0);
        }
    }

    if kind == DriverKind::SqlServer {
        // Without the right to see it, the charts stay flat.
        match run_rows(conn, &sqlserver_counters_sql(database), 1).await {
            Ok((cols, rows)) => {
                if let Some(row) = rows.first() {
                    let get = |name: &str| col_at(&cols, row, &[name]).map(val_u64).unwrap_or(0);
                    snap.uptime_sec = get("uptime_sec");
                    snap.xact_commit = get("xact_commit");
                    snap.blks_read = get("blks_read");
                    snap.blks_hit = get("page_lookups").saturating_sub(snap.blks_read);
                    snap.tup_inserted = get("tup_inserted");
                    snap.tup_updated = get("tup_updated");
                    snap.tup_deleted = get("tup_deleted");
                    snap.tup_fetched = get("tup_fetched");
                }
            }
            Err(e) => tracing::info!("server counters: {e}"),
        }
    }

    if matches!(kind, DriverKind::Postgres | DriverKind::SqlServer)
        && let Some(sql) = session_counts_sql_for(kind, database)
        && let Ok((scols, srows)) = run_rows(conn, &sql, 50).await
    {
        let mut pairs: Vec<(String, u64)> = Vec::new();
        for r in &srows {
            let state = col_at(&scols, r, &["state"])
                .map(val_str)
                .unwrap_or_default();
            let cnt = col_at(&scols, r, &["cnt"]).map(val_u64).unwrap_or(0);
            pairs.push((state, cnt));
        }
        apply_pg_session_counts(&mut snap, pairs.iter().map(|(s, c)| (s.as_str(), *c)));
    } else if kind == DriverKind::MySql
        && let Ok((_, srows)) = run_rows(conn, mysql_global_status_sql(), 50).await
    {
        let pairs: Vec<(String, String)> = srows
            .iter()
            .filter_map(|r| match r.as_slice() {
                [k, v, ..] => Some((val_str(k), val_str(v))),
                _ => None,
            })
            .collect();
        apply_mysql_status(
            &mut snap,
            pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        );
    } else if kind == DriverKind::Sqlite {
        snap.sessions_total = 1;
        snap.sessions_active = 1;
        snap.max_connections = 1;
        let pragma = |name: &'static str| async move {
            run_rows(conn, &format!("PRAGMA {name}"), 1)
                .await
                .ok()
                .and_then(|(_, rows)| rows.into_iter().next())
                .and_then(|row| row.into_iter().next())
        };
        let page_size = pragma("page_size").await.map(|v| val_u64(&v)).unwrap_or(0);
        let pages = pragma("page_count").await.map(|v| val_u64(&v)).unwrap_or(0);
        let free = pragma("freelist_count")
            .await
            .map(|v| val_u64(&v))
            .unwrap_or(0);
        snap.file_bytes = pages * page_size;
        snap.free_bytes = free * page_size;
        snap.journal_mode = pragma("journal_mode")
            .await
            .map(|v| val_str(&v))
            .unwrap_or_default();
    }

    Ok(snap)
}

async fn collect_sessions(
    conn: &dyn Connection,
    kind: DriverKind,
    database: Option<&str>,
) -> rowlens_core::Result<(Vec<ProcessInfo>, Vec<(String, String)>, Option<String>)> {
    let proc_sql = list_processes_sql_for(kind, database);
    let (cols, rows) = run_rows(conn, &proc_sql, 200).await?;
    let processes: Vec<ProcessInfo> = rows
        .iter()
        .map(|row| row_to_process(&cols, row, kind))
        .collect();

    let mut pairs = Vec::new();
    let mut note = None;
    if let Some(sql) = blocking_pairs_sql(kind) {
        match collect_pairs(conn, sql).await {
            Ok(p) => pairs = p,
            Err(e) => {
                tracing::info!("blocking pairs: {e}");
                note = Some(
                    "Lock waits cannot be shown, and without PROCESS privilege only your own \
                     sessions are listed."
                        .to_owned(),
                );
            }
        }
    }
    Ok((processes, pairs, note))
}

async fn collect_locks(
    conn: &dyn Connection,
    kind: DriverKind,
    database: Option<&str>,
) -> (Vec<LockInfo>, Option<String>) {
    let Some(sql) = locks_sql_for(kind, database) else {
        return (
            Vec::new(),
            Some(format!("{kind} has no list of locks to show.")),
        );
    };
    match run_rows(conn, &sql, 200).await {
        Ok((cols, rows)) => {
            let locks = rows
                .iter()
                .map(|r| LockInfo {
                    pid: col_at(&cols, r, &["pid"]).map(val_str).unwrap_or_default(),
                    user: col_at(&cols, r, &["user"]).map(val_str).unwrap_or_default(),
                    database: col_at(&cols, r, &["db"]).map(val_str).unwrap_or_default(),
                    lock_type: col_at(&cols, r, &["lock_type"])
                        .map(val_str)
                        .unwrap_or_default(),
                    relation: col_at(&cols, r, &["relation"])
                        .map(val_str)
                        .unwrap_or_default(),
                    mode: col_at(&cols, r, &["mode"]).map(val_str).unwrap_or_default(),
                    granted: col_at(&cols, r, &["granted"]).map(val_bool).unwrap_or(true),
                    state: col_at(&cols, r, &["state"])
                        .map(val_str)
                        .unwrap_or_default(),
                    query: col_at(&cols, r, &["query"])
                        .map(val_str)
                        .unwrap_or_default(),
                })
                .collect();
            (locks, None)
        }
        Err(e) => (
            Vec::new(),
            Some(format!(
                "Unable to query locks (may require elevated privileges): {e}"
            )),
        ),
    }
}

async fn collect_prepared_xacts(
    conn: &dyn Connection,
    kind: DriverKind,
    database: Option<&str>,
) -> (Vec<PreparedXactInfo>, Option<String>) {
    let Some(sql) = prepared_xacts_sql_for(kind, database) else {
        return (
            Vec::new(),
            Some(format!("{kind} has no prepared transactions.")),
        );
    };
    match run_rows(conn, &sql, 200).await {
        Ok((cols, rows)) => {
            let xacts = rows
                .iter()
                .map(|r| PreparedXactInfo {
                    xid: col_at(&cols, r, &["xid", "formatid"])
                        .map(val_str)
                        .unwrap_or_default(),
                    gid: col_at(&cols, r, &["gid", "data"])
                        .map(val_str)
                        .unwrap_or_default(),
                    prepared_at: col_at(&cols, r, &["prepared_at"])
                        .map(val_str)
                        .unwrap_or_default(),
                    owner: col_at(&cols, r, &["owner"])
                        .map(val_str)
                        .unwrap_or_default(),
                    database: col_at(&cols, r, &["database"])
                        .map(val_str)
                        .unwrap_or_default(),
                })
                .collect();
            (xacts, None)
        }
        Err(e) => (
            Vec::new(),
            Some(format!("Unable to query prepared transactions: {e}")),
        ),
    }
}

async fn collect_settings(
    conn: &dyn Connection,
    kind: DriverKind,
) -> Result<Vec<ServerSetting>, String> {
    if kind == DriverKind::Sqlite {
        let pragmas = [
            "journal_mode",
            "synchronous",
            "cache_size",
            "page_size",
            "foreign_keys",
            "encoding",
            "temp_store",
        ];
        let mut out = Vec::new();
        for p in pragmas {
            let sql = format!("PRAGMA {p}");
            if let Ok((_, rows)) = run_rows(conn, &sql, 5).await
                && let Some(val) = rows.first().and_then(|r| r.first())
            {
                out.push(ServerSetting {
                    name: p.to_owned(),
                    setting: val_str(val),
                    unit: String::new(),
                    category: "SQLite PRAGMA".to_owned(),
                });
            }
        }
        return Ok(out);
    }

    let Some(sql) = configuration_sql(kind) else {
        return Ok(Vec::new());
    };
    match run_rows(conn, sql, 1000).await {
        Ok((cols, rows)) => Ok(rows
            .iter()
            .map(|r| ServerSetting {
                name: col_at(&cols, r, &["name", "variable_name"])
                    .map(val_str)
                    .unwrap_or_default(),
                setting: col_at(&cols, r, &["setting", "value"])
                    .map(val_str)
                    .unwrap_or_default(),
                unit: col_at(&cols, r, &["unit"]).map(val_str).unwrap_or_default(),
                category: col_at(&cols, r, &["category"])
                    .map(val_str)
                    .unwrap_or_else(|| "Server Variable".to_owned()),
            })
            .collect()),
        Err(e) => {
            tracing::info!("dashboard configuration: {e}");
            Err(
                "Unable to read the server configuration (this may need extra \
                 privileges). Open the tab again to retry."
                    .to_owned(),
            )
        }
    }
}

fn row_to_process(cols: &[String], row: &[Value], kind: DriverKind) -> ProcessInfo {
    let col =
        |names: &[&str]| -> String { col_at(cols, row, names).map(val_str).unwrap_or_default() };
    if kind == DriverKind::Sqlite {
        return ProcessInfo {
            id: col(&["seq"]),
            user: "local".into(),
            host: "file".into(),
            db: Some(col(&["name"])).filter(|s| !s.is_empty()),
            state: "attached".into(),
            time_sec: 0,
            info: col(&["file"]),
        };
    }
    let time_sec = col(&["time_sec", "time"]).parse::<u64>().unwrap_or(0);
    let db = col(&["db"]);
    ProcessInfo {
        id: col(&["id"]),
        user: col(&["user"]),
        host: col(&["host"]),
        db: (!db.is_empty()).then_some(db),
        state: col(&["state", "command"]),
        time_sec,
        info: col(&["info"]),
    }
}

async fn collect_pairs(
    conn: &dyn Connection,
    sql: &str,
) -> rowlens_core::Result<Vec<(String, String)>> {
    let mut stream = conn.execute(sql, 500).await?;
    let mut out = Vec::new();
    while let Some(ev) = stream.next().await {
        if let QueryEvent::Rows(rows) = ev? {
            for row in rows {
                if let [w, b, ..] = row.as_slice()
                    && !matches!(w, Value::Null)
                    && !matches!(b, Value::Null)
                {
                    out.push((w.display().trim().to_owned(), b.display().trim().to_owned()));
                }
            }
        }
    }
    Ok(out)
}

#[derive(Clone)]
struct ChartSeries {
    label: &'static str,
    color: Hsla,
    values: Vec<f64>,
    latest: String,
}

fn render_chart_card(
    title: &'static str,
    series: Vec<ChartSeries>,
    theme: &gpui_kit::component::theme::Theme,
) -> impl IntoElement {
    let max_val = series
        .iter()
        .flat_map(|s| s.values.iter().copied())
        .fold(0.0_f64, f64::max)
        .max(1.0);
    // Headroom, then a round number for the axis label (1, 2, 5, 10, ...).
    let y_max = nice_ceil(max_val * 1.15);
    let grid_color = theme.border.opacity(0.6);
    let has_data = series.iter().any(|s| s.values.len() >= 2);

    let paint_series = series.clone();

    v_flex()
        .flex_1()
        .min_w_0()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.tab_bar)
        .p_2()
        .gap_1p5()
        // Title and legend on their own lines, so every card of a row has
        // the same height whatever the legend's length.
        .child(
            v_flex()
                .gap_0p5()
                .child(div().text_xs().font_semibold().truncate().child(title))
                .child(
                    h_flex()
                        .gap_2()
                        .overflow_hidden()
                        .children(series.iter().map(|s| {
                            h_flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .child(div().size(px(7.)).rounded_full().bg(s.color))
                                .child(
                                    div()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("{}: {}", s.label, s.latest)),
                                )
                        })),
                ),
        )
        .child(
            div()
                .relative()
                .h(px(108.))
                .w_full()
                .bg(theme.background.opacity(0.5))
                .rounded_sm()
                .border_1()
                .border_color(theme.border.opacity(0.5))
                .child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .left(px(4.))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format_rate(y_max)),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(2.))
                        .left(px(4.))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("0"),
                )
                .when(!has_data, |el| {
                    el.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Collecting samples…"),
                    )
                })
                .child(
                    canvas(
                        move |bounds, _, _| bounds,
                        move |bounds, _, window, _| {
                            let w = f32::from(bounds.size.width);
                            let h = f32::from(bounds.size.height);
                            if w < 10.0 || h < 10.0 {
                                return;
                            }
                            let left_pad = 4.0;
                            let right_pad = 4.0;
                            let top_pad = 6.0;
                            let bottom_pad = 6.0;
                            let plot_w = (w - left_pad - right_pad).max(1.0);
                            let plot_h = (h - top_pad - bottom_pad).max(1.0);
                            let ox = f32::from(bounds.origin.x) + left_pad;
                            let oy = f32::from(bounds.origin.y) + top_pad;

                            // Horizontal gridlines (25%, 50%, 75%)
                            for frac in [0.25_f32, 0.5, 0.75] {
                                let y = oy + plot_h * frac;
                                let mut grid = PathBuilder::stroke(px(1.0));
                                grid.move_to(point(px(ox), px(y)));
                                grid.line_to(point(px(ox + plot_w), px(y)));
                                if let Ok(p) = grid.build() {
                                    window.paint_path(p, grid_color);
                                }
                            }

                            // Series lines
                            for s in &paint_series {
                                let n = s.values.len();
                                if n < 2 {
                                    continue;
                                }
                                let mut path = PathBuilder::stroke(px(1.75));
                                for (i, &val) in s.values.iter().enumerate() {
                                    let x = ox + (i as f32 / (n - 1) as f32) * plot_w;
                                    let norm = (val / y_max).clamp(0.0, 1.0) as f32;
                                    let y = oy + plot_h * (1.0 - norm);
                                    let pt = point(px(x), px(y));
                                    if i == 0 {
                                        path.move_to(pt);
                                    } else {
                                        path.line_to(pt);
                                    }
                                }
                                if let Ok(p) = path.build() {
                                    window.paint_path(p, s.color);
                                }
                            }
                        },
                    )
                    // Without a size the canvas gets no height and draws nothing.
                    .absolute()
                    .inset_0()
                    .size_full(),
                ),
        )
}

/// Smallest 1, 2 or 5 times a power of ten that is at least `v` (`v` > 0).
fn nice_ceil(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        return 1.0;
    }
    let magnitude = 10f64.powf(v.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * magnitude)
        .find(|&n| n >= v * (1.0 - 1e-9))
        .unwrap_or(10.0 * magnitude)
}

fn kpi_card(
    label: &'static str,
    value: String,
    accent: Option<Hsla>,
    theme: &gpui_kit::component::theme::Theme,
) -> impl IntoElement {
    v_flex()
        .flex_1()
        .min_w(px(120.))
        .px_2p5()
        .py_1p5()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.tab_bar)
        .child(
            div()
                .text_xs()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(
            div()
                .text_sm()
                .font_semibold()
                .truncate()
                .text_color(accent.unwrap_or(theme.foreground))
                .child(value),
        )
}

impl Render for DashboardPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let kind = self.ctx.kind();
        // Cancelling or killing sessions changes the server: not on a
        // read-only connection.
        let can_kill = kind != DriverKind::Sqlite && !self.ctx.source.read_only;

        let snap = self.history.latest_snapshot().cloned().unwrap_or_default();
        let latest = self.history.latest_point().cloned().unwrap_or_default();
        let cache_hit = self.history.cache_hit_ratio();

        let version_str = if snap.version.is_empty() {
            "—".to_owned()
        } else {
            snap.version.clone()
        };
        let uptime_str = if snap.uptime_sec > 0 {
            format_uptime(snap.uptime_sec)
        } else {
            "—".to_owned()
        };
        let conn_str = if snap.max_connections > 0 {
            format!(
                "{} active / {} (max {})",
                snap.sessions_active, snap.sessions_total, snap.max_connections
            )
        } else {
            format!("{} active / {}", snap.sessions_active, snap.sessions_total)
        };
        let sqlite = kind == DriverKind::Sqlite;
        let cache_str = cache_hit
            .map(|r| format!("{r:.1}%"))
            .unwrap_or_else(|| "—".to_owned());
        let cache_color = cache_hit.map(|r| {
            if r >= 95.0 {
                theme.success
            } else {
                theme.warning
            }
        });
        let tps_str = format!(
            "{} /s",
            format_rate(latest.commits_per_sec + latest.rollbacks_per_sec)
        );

        let points = self.history.points();
        let sessions_chart = render_chart_card(
            "Server Sessions",
            vec![
                ChartSeries {
                    label: "Total",
                    color: theme.info,
                    values: points.iter().map(|p| p.sessions_total).collect(),
                    latest: format_rate(latest.sessions_total),
                },
                ChartSeries {
                    label: "Active",
                    color: theme.success,
                    values: points.iter().map(|p| p.sessions_active).collect(),
                    latest: format_rate(latest.sessions_active),
                },
                ChartSeries {
                    label: "Idle",
                    color: theme.muted_foreground,
                    values: points.iter().map(|p| p.sessions_idle).collect(),
                    latest: format_rate(latest.sessions_idle),
                },
                ChartSeries {
                    label: "Idle in Tx",
                    color: theme.warning,
                    values: points.iter().map(|p| p.sessions_idle_in_tx).collect(),
                    latest: format_rate(latest.sessions_idle_in_tx),
                },
            ],
            &theme,
        );

        let tps_chart = render_chart_card(
            "Transactions / sec",
            vec![
                ChartSeries {
                    label: "Commits",
                    color: theme.success,
                    values: points.iter().map(|p| p.commits_per_sec).collect(),
                    latest: format_rate(latest.commits_per_sec),
                },
                ChartSeries {
                    label: "Rollbacks",
                    color: theme.danger,
                    values: points.iter().map(|p| p.rollbacks_per_sec).collect(),
                    latest: format_rate(latest.rollbacks_per_sec),
                },
            ],
            &theme,
        );

        let tuples_chart = render_chart_card(
            "Tuples In / Out (per sec)",
            vec![
                ChartSeries {
                    label: "Fetched",
                    color: theme.info,
                    values: points.iter().map(|p| p.tup_fetched_per_sec).collect(),
                    latest: format_rate(latest.tup_fetched_per_sec),
                },
                ChartSeries {
                    label: "Inserted",
                    color: theme.success,
                    values: points.iter().map(|p| p.tup_inserted_per_sec).collect(),
                    latest: format_rate(latest.tup_inserted_per_sec),
                },
                ChartSeries {
                    label: "Updated",
                    color: theme.warning,
                    values: points.iter().map(|p| p.tup_updated_per_sec).collect(),
                    latest: format_rate(latest.tup_updated_per_sec),
                },
                ChartSeries {
                    label: "Deleted",
                    color: theme.danger,
                    values: points.iter().map(|p| p.tup_deleted_per_sec).collect(),
                    latest: format_rate(latest.tup_deleted_per_sec),
                },
            ],
            &theme,
        );

        let block_io_chart = render_chart_card(
            "Block I/O (per sec)",
            vec![
                ChartSeries {
                    label: "Buffer Hits",
                    color: theme.success,
                    values: points.iter().map(|p| p.blks_hit_per_sec).collect(),
                    latest: format_rate(latest.blks_hit_per_sec),
                },
                ChartSeries {
                    label: "Disk Reads",
                    color: theme.danger,
                    values: points.iter().map(|p| p.blks_read_per_sec).collect(),
                    latest: format_rate(latest.blks_read_per_sec),
                },
            ],
            &theme,
        );

        let filter_q = self.filter_text.trim().to_ascii_lowercase();
        let waiting_count = self
            .tree
            .iter()
            .filter(|r| !r.blocked_by.is_empty())
            .count();

        let filtered_sessions: Vec<BlockingRow> = self
            .tree
            .iter()
            .filter(|r| {
                let p = &self.processes[r.index];
                let pass_mode = match self.session_filter {
                    SessionFilter::All => true,
                    SessionFilter::ActiveOnly => is_active_state(kind, &p.state),
                    SessionFilter::BlockingOnly => r.blocking_count > 0 || !r.blocked_by.is_empty(),
                };
                if !pass_mode {
                    return false;
                }
                if filter_q.is_empty() {
                    return true;
                }
                p.id.to_ascii_lowercase().contains(&filter_q)
                    || p.user.to_ascii_lowercase().contains(&filter_q)
                    || p.db
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&filter_q)
                    || p.state.to_ascii_lowercase().contains(&filter_q)
                    || p.info.to_ascii_lowercase().contains(&filter_q)
            })
            .cloned()
            .collect();

        let filtered_locks: Vec<&LockInfo> = self
            .locks
            .iter()
            .filter(|l| {
                filter_q.is_empty()
                    || l.pid.to_ascii_lowercase().contains(&filter_q)
                    || l.user.to_ascii_lowercase().contains(&filter_q)
                    || l.relation.to_ascii_lowercase().contains(&filter_q)
                    || l.mode.to_ascii_lowercase().contains(&filter_q)
                    || l.lock_type.to_ascii_lowercase().contains(&filter_q)
            })
            .collect();

        let filtered_xacts: Vec<&PreparedXactInfo> = self
            .prepared_xacts
            .iter()
            .filter(|x| {
                filter_q.is_empty()
                    || x.xid.to_ascii_lowercase().contains(&filter_q)
                    || x.gid.to_ascii_lowercase().contains(&filter_q)
                    || x.owner.to_ascii_lowercase().contains(&filter_q)
                    || x.database.to_ascii_lowercase().contains(&filter_q)
            })
            .collect();

        let filtered_settings: Vec<&ServerSetting> = self
            .settings
            .iter()
            .filter(|s| {
                filter_q.is_empty()
                    || s.name.to_ascii_lowercase().contains(&filter_q)
                    || s.setting.to_ascii_lowercase().contains(&filter_q)
                    || s.category.to_ascii_lowercase().contains(&filter_q)
            })
            .collect();

        v_flex()
            .size_full()
            .bg(theme.background)
            // Top toolbar
            .child(
                h_flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .items_center()
                    .child(div().text_sm().font_semibold().child("Dashboard"))
                    .when(kind != DriverKind::Sqlite, |bar| {
                        bar.child(
                            div()
                                .w(px(crate::pick::TOOLBAR_SELECT_WIDTH))
                                .cursor_pointer()
                                .child(crate::pick::select(&self.db_select)),
                        )
                    })
                    .child(
                        Button::new("dash-refresh")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .label("Refresh")
                            .disabled(self.manual_loading)
                            .pointer_if(!self.manual_loading)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.refresh(
                                    this.active_tab == ActivityTab::Configuration,
                                    true,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .when(!sqlite, |bar| {
                        bar.child(
                            Button::new("dash-auto")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .icon(crate::icons::LIVE)
                                .label("Live (2s)")
                                .selected(self.auto_refresh)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let on = !this.auto_refresh;
                                    this.set_auto_refresh(on, window, cx);
                                })),
                        )
                        .child(
                            Button::new("dash-charts")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .icon(crate::icons::CHART)
                                .label("Graphs")
                                .selected(self.show_charts)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_charts = !this.show_charts;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("dash-clear")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .icon(crate::icons::CLEAR)
                                .label("Clear Graphs")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.history.clear();
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(if waiting_count > 0 {
                                theme.danger
                            } else {
                                theme.muted_foreground
                            })
                            .child({
                                let n = self.processes.len();
                                let sessions =
                                    format!("{n} session{}", if n == 1 { "" } else { "s" });
                                if waiting_count > 0 {
                                    format!("{sessions} · {waiting_count} waiting on locks")
                                } else {
                                    sessions
                                }
                            }),
                    ),
            )
            // Error banner
            .when_some(self.error.clone(), |this, err| {
                this.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .text_xs()
                        .text_color(theme.danger)
                        .border_b_1()
                        .border_color(theme.border)
                        .child(err),
                )
            })
            .when(
                kind == DriverKind::MySql && self.database.is_some(),
                |this| {
                    this.child(
                        div()
                            .px_3()
                            .py_1p5()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                "MySQL reports these metrics for the whole server; \
                             sessions and locks below are for this database.",
                            ),
                    )
                },
            )
            // KPI summary strip + 2x2 graphs
            .when(self.show_charts && !sqlite, |this| {
                this.child(
                    v_flex()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .gap_2()
                                .child(kpi_card("Server", version_str.clone(), None, &theme))
                                .child(kpi_card("Uptime", uptime_str, None, &theme))
                                .child(kpi_card("Connections", conn_str, None, &theme))
                                .child(kpi_card("Cache Hit Ratio", cache_str, cache_color, &theme))
                                .child(kpi_card("Transactions", tps_str, None, &theme)),
                        )
                        .child(h_flex().gap_2().child(sessions_chart).child(tps_chart))
                        .child(h_flex().gap_2().child(tuples_chart).child(block_io_chart)),
                )
            })
            // SQLite has no server: the file's own figures instead of charts.
            .when(sqlite, |this| {
                let mb = |bytes: u64| {
                    if bytes >= 1 << 20 {
                        format!("{:.1} MB", bytes as f64 / (1u64 << 20) as f64)
                    } else {
                        format!("{:.1} KB", bytes as f64 / 1024.0)
                    }
                };
                this.child(
                    h_flex()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(kpi_card("Engine", version_str.clone(), None, &theme))
                        .child(kpi_card("File size", mb(snap.file_bytes), None, &theme))
                        .child(kpi_card(
                            "Free (reusable)",
                            mb(snap.free_bytes),
                            None,
                            &theme,
                        ))
                        .child(kpi_card(
                            "Journal mode",
                            if snap.journal_mode.is_empty() {
                                "—".to_owned()
                            } else {
                                snap.journal_mode.clone()
                            },
                            None,
                            &theme,
                        )),
                )
            })
            // Server Activity tab bar + filters
            .child(
                h_flex()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.title_bar)
                    .items_center()
                    .child(
                        Button::new("tab-sessions")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .label(format!("Sessions ({})", self.processes.len()))
                            .selected(self.active_tab == ActivityTab::Sessions)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_tab(ActivityTab::Sessions, window, cx);
                            })),
                    )
                    .when(!sqlite, |bar| {
                        bar.child(
                            Button::new("tab-locks")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label(format!("Locks ({})", self.locks.len()))
                                .selected(self.active_tab == ActivityTab::Locks)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_tab(ActivityTab::Locks, window, cx);
                                })),
                        )
                        .child(
                            Button::new("tab-prepared")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label(format!("Prepared Xacts ({})", self.prepared_xacts.len()))
                                .selected(self.active_tab == ActivityTab::PreparedXacts)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_tab(ActivityTab::PreparedXacts, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("tab-config")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .label("Configuration")
                            .selected(self.active_tab == ActivityTab::Configuration)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_tab(ActivityTab::Configuration, window, cx);
                            })),
                    )
                    .child(div().flex_1())
                    .when(self.active_tab == ActivityTab::Sessions, |bar| {
                        bar.child(
                            Button::new("sf-all")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label("All")
                                .selected(self.session_filter == SessionFilter::All)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.session_filter = SessionFilter::All;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("sf-active")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label("Active")
                                .selected(self.session_filter == SessionFilter::ActiveOnly)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.session_filter = SessionFilter::ActiveOnly;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("sf-blocking")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label("Blocking")
                                .selected(self.session_filter == SessionFilter::BlockingOnly)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.session_filter = SessionFilter::BlockingOnly;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .w(px(220.))
                            .child(Input::new(&self.filter_input).small()),
                    ),
            )
            // Activity Tab Content
            .child(match self.active_tab {
                ActivityTab::Sessions => {
                    let note = self.blocking_note.clone();
                    let mono = theme.mono_font_family.clone();
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .when_some(note, |this, n| {
                            this.child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .text_xs()
                                    .text_color(theme.warning)
                                    .child(n),
                            )
                        })
                        .child(
                            h_flex()
                                .px_3()
                                .py_1p5()
                                .gap_2()
                                .border_b_1()
                                .border_color(theme.border)
                                .bg(theme.title_bar)
                                .text_xs()
                                .font_semibold()
                                .child(div().w(px(70.)).child("PID"))
                                .child(div().w(px(95.)).child("User"))
                                .child(div().w(px(105.)).child("Database"))
                                .child(div().w(px(105.)).child("Host"))
                                .child(div().w(px(90.)).child("State"))
                                .child(div().w(px(55.)).child("Time (s)"))
                                .child(div().flex_1().child("Query / Info"))
                                .when(can_kill, |this| {
                                    this.child(div().w(px(130.)).child("Actions"))
                                }),
                        )
                        .child(
                            div()
                                .id("dash-sessions-rows")
                                .flex_1()
                                .overflow_scroll()
                                .when(filtered_sessions.is_empty() && !self.loading, |this| {
                                    this.child(
                                        div()
                                            .px_3()
                                            .py_2()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("No matching sessions."),
                                    )
                                })
                                .children(filtered_sessions.iter().map(|r| {
                                    let ix = r.index;
                                    let p = &self.processes[ix];
                                    let pid = parse_process_id(&p.id).ok();
                                    let (p_cancel, p_kill) = (p.clone(), p.clone());
                                    let cancel_sql = pid.and_then(|id| kill_query_sql(kind, id));
                                    let kill_sql = pid.and_then(|id| kill_connection_sql(kind, id));
                                    let state_color = if p.state.eq_ignore_ascii_case("active") {
                                        theme.success
                                    } else if p.state.starts_with("idle in transaction") {
                                        theme.warning
                                    } else {
                                        theme.muted_foreground
                                    };
                                    h_flex()
                                        .px_3()
                                        .py_1()
                                        .gap_2()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .text_xs()
                                        .items_center()
                                        .when(r.blocking_count > 0, |row| {
                                            row.bg(theme.danger.opacity(0.08))
                                        })
                                        .child(
                                            h_flex()
                                                .w(px(70.))
                                                .pl(px(10. * r.depth.min(6) as f32))
                                                .child(div().truncate().child(if r.depth > 0 {
                                                    format!("└ {}", p.id)
                                                } else {
                                                    p.id.clone()
                                                })),
                                        )
                                        .child(div().w(px(95.)).truncate().child(p.user.clone()))
                                        .child(
                                            div()
                                                .w(px(105.))
                                                .truncate()
                                                .child(p.db.clone().unwrap_or_default()),
                                        )
                                        .child(div().w(px(105.)).truncate().child(p.host.clone()))
                                        .child(
                                            div()
                                                .w(px(90.))
                                                .truncate()
                                                .text_color(state_color)
                                                .child(p.state.clone()),
                                        )
                                        .child(div().w(px(55.)).child(p.time_sec.to_string()))
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .when(r.blocking_count > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px_1()
                                                            .rounded_sm()
                                                            .bg(theme.danger)
                                                            .text_color(theme.background)
                                                            .child(format!(
                                                                "blocks {}",
                                                                r.blocking_count
                                                            )),
                                                    )
                                                })
                                                .when(!r.blocked_by.is_empty(), |row| {
                                                    row.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px_1()
                                                            .rounded_sm()
                                                            .border_1()
                                                            .border_color(theme.warning)
                                                            .text_color(theme.warning)
                                                            .child(format!(
                                                                "waits for {}",
                                                                r.blocked_by.join(", ")
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .font_family(mono.clone())
                                                        .truncate()
                                                        .child(
                                                            p.info
                                                                .split_whitespace()
                                                                .collect::<Vec<_>>()
                                                                .join(" "),
                                                        ),
                                                ),
                                        )
                                        .when(can_kill, |this| {
                                            this.child(
                                                h_flex()
                                                    .w(px(130.))
                                                    .gap_1()
                                                    .when_some(cancel_sql, |row, sql| {
                                                        row.child(
                                                            Button::new(("dash-cancel", ix))
                                                                .cursor_pointer()
                                                                .small()
                                                                .ghost()
                                                                .icon(crate::icons::CANCEL_QUERY)
                                                                .label("Cancel")
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.confirm_kill(
                                                                            "Cancel query",
                                                                            &p_cancel,
                                                                            sql.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                    })
                                                    .when_some(kill_sql, |row, sql| {
                                                        row.child(
                                                            Button::new(("dash-kill", ix))
                                                                .cursor_pointer()
                                                                .small()
                                                                .ghost()
                                                                .icon(crate::icons::KILL)
                                                                .label("Kill")
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.confirm_kill(
                                                                            "Kill session",
                                                                            &p_kill,
                                                                            sql.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                    }),
                                            )
                                        })
                                })),
                        )
                        .into_any_element()
                }
                ActivityTab::Locks => {
                    let note = self.locks_note.clone();
                    let mono = theme.mono_font_family.clone();
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .when_some(note, |this, n| {
                            this.child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .text_xs()
                                    .text_color(theme.warning)
                                    .child(n),
                            )
                        })
                        .child(
                            h_flex()
                                .px_3()
                                .py_1p5()
                                .gap_2()
                                .border_b_1()
                                .border_color(theme.border)
                                .bg(theme.title_bar)
                                .text_xs()
                                .font_semibold()
                                .child(div().w(px(70.)).child("PID"))
                                .child(div().w(px(90.)).child("User"))
                                .child(div().w(px(100.)).child("Database"))
                                .child(div().w(px(100.)).child("Type"))
                                .child(div().w(px(140.)).child("Relation"))
                                .child(div().w(px(150.)).child("Mode"))
                                .child(div().w(px(75.)).child("Granted"))
                                .child(div().flex_1().child("Query")),
                        )
                        .child(
                            div()
                                .id("dash-locks-rows")
                                .flex_1()
                                .overflow_scroll()
                                .when(filtered_locks.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .px_3()
                                            .py_2()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("No active locks found."),
                                    )
                                })
                                .children(filtered_locks.iter().map(|l| {
                                    h_flex()
                                        .px_3()
                                        .py_1()
                                        .gap_2()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .text_xs()
                                        .items_center()
                                        .when(!l.granted, |row| row.bg(theme.warning.opacity(0.08)))
                                        .child(div().w(px(70.)).truncate().child(l.pid.clone()))
                                        .child(div().w(px(90.)).truncate().child(l.user.clone()))
                                        .child(
                                            div().w(px(100.)).truncate().child(l.database.clone()),
                                        )
                                        .child(
                                            div().w(px(100.)).truncate().child(l.lock_type.clone()),
                                        )
                                        .child(
                                            div().w(px(140.)).truncate().child(l.relation.clone()),
                                        )
                                        .child(div().w(px(150.)).truncate().child(l.mode.clone()))
                                        .child(
                                            div()
                                                .w(px(75.))
                                                .text_color(if l.granted {
                                                    theme.success
                                                } else {
                                                    theme.danger
                                                })
                                                .child(if l.granted {
                                                    "Granted"
                                                } else {
                                                    "Waiting"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .font_family(mono.clone())
                                                .truncate()
                                                .child(
                                                    l.query
                                                        .split_whitespace()
                                                        .collect::<Vec<_>>()
                                                        .join(" "),
                                                ),
                                        )
                                })),
                        )
                        .into_any_element()
                }
                ActivityTab::PreparedXacts => {
                    let note = self.prepared_note.clone();
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .when_some(note, |this, n| {
                            this.child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .text_xs()
                                    .text_color(theme.warning)
                                    .child(n),
                            )
                        })
                        .child(
                            h_flex()
                                .px_3()
                                .py_1p5()
                                .gap_2()
                                .border_b_1()
                                .border_color(theme.border)
                                .bg(theme.title_bar)
                                .text_xs()
                                .font_semibold()
                                .child(div().w(px(100.)).child("XID"))
                                .child(div().flex_1().child("GID"))
                                .child(div().w(px(180.)).child("Prepared At"))
                                .child(div().w(px(120.)).child("Owner"))
                                .child(div().w(px(120.)).child("Database")),
                        )
                        .child(
                            div()
                                .id("dash-prepared-rows")
                                .flex_1()
                                .overflow_scroll()
                                .when(filtered_xacts.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .px_3()
                                            .py_2()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("No prepared transactions."),
                                    )
                                })
                                .children(filtered_xacts.iter().map(|x| {
                                    h_flex()
                                        .px_3()
                                        .py_1()
                                        .gap_2()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .text_xs()
                                        .items_center()
                                        .child(div().w(px(100.)).truncate().child(x.xid.clone()))
                                        .child(div().flex_1().truncate().child(x.gid.clone()))
                                        .child(
                                            div()
                                                .w(px(180.))
                                                .truncate()
                                                .child(x.prepared_at.clone()),
                                        )
                                        .child(div().w(px(120.)).truncate().child(x.owner.clone()))
                                        .child(
                                            div().w(px(120.)).truncate().child(x.database.clone()),
                                        )
                                })),
                        )
                        .into_any_element()
                }
                ActivityTab::Configuration => {
                    let mono = theme.mono_font_family.clone();
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .child(
                            h_flex()
                                .px_3()
                                .py_1p5()
                                .gap_2()
                                .border_b_1()
                                .border_color(theme.border)
                                .bg(theme.title_bar)
                                .text_xs()
                                .font_semibold()
                                .child(div().w(px(260.)).child("Parameter"))
                                .child(div().flex_1().child("Value"))
                                .child(div().w(px(90.)).child("Unit"))
                                .child(div().w(px(220.)).child("Category")),
                        )
                        .child(
                            div()
                                .id("dash-config-rows")
                                .flex_1()
                                .overflow_scroll()
                                .when(filtered_settings.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .px_3()
                                            .py_2()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(self.settings_note.clone().unwrap_or_else(
                                                || "No configuration parameters found.".to_owned(),
                                            )),
                                    )
                                })
                                .children(filtered_settings.iter().map(|s| {
                                    h_flex()
                                        .px_3()
                                        .py_1()
                                        .gap_2()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .text_xs()
                                        .items_center()
                                        .child(
                                            div()
                                                .w(px(260.))
                                                .font_family(mono.clone())
                                                .truncate()
                                                .child(s.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .font_family(mono.clone())
                                                .truncate()
                                                .child(s.setting.clone()),
                                        )
                                        .child(
                                            div()
                                                .w(px(90.))
                                                .truncate()
                                                .text_color(theme.muted_foreground)
                                                .child(s.unit.clone()),
                                        )
                                        .child(
                                            div()
                                                .w(px(220.))
                                                .truncate()
                                                .text_color(theme.muted_foreground)
                                                .child(s.category.clone()),
                                        )
                                })),
                        )
                        .into_any_element()
                }
            })
    }
}

#[cfg(test)]
mod nice_ceil_tests {
    use super::nice_ceil;

    #[test]
    fn rounds_up_to_one_two_five() {
        assert_eq!(nice_ceil(1.15), 2.0);
        assert_eq!(nice_ceil(0.0), 1.0);
        assert_eq!(nice_ceil(3.0), 5.0);
        assert_eq!(nice_ceil(5.0), 5.0);
        assert_eq!(nice_ceil(57.0), 100.0);
        assert!((nice_ceil(0.3) - 0.5).abs() < 1e-12);
    }
}
