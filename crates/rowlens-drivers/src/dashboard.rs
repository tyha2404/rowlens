//! Server Dashboard data models, SQL builders, and time-series rate tracking.
//!
//! Server dashboard metrics across PostgreSQL, MySQL/MariaDB, and
//! SQLite:
//! - Real-time metrics snapshots & per-second rate history (Sessions,
//!   Transactions/s, Tuples In/Out, Block I/O, Cache Hit Ratio).
//! - Server Activity queries: Locks, Prepared Transactions, and Server
//!   Configuration (paired with `admin::list_processes_sql` /
//!   `admin::blocking_pairs_sql` for Sessions).

use std::collections::VecDeque;

use rowlens_core::DriverKind;

/// Maximum number of samples kept in [`MetricsHistory`].
pub const MAX_HISTORY_POINTS: usize = 60;

/// Raw cumulative counters and point-in-time server info collected in one poll.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetricsSnapshot {
    /// Monotonic or epoch timestamp in milliseconds when the sample was taken.
    pub timestamp_ms: u64,
    pub version: String,
    pub uptime_sec: u64,
    pub max_connections: u64,

    // Sessions (point-in-time counts)
    pub sessions_total: u64,
    pub sessions_active: u64,
    pub sessions_idle: u64,
    pub sessions_idle_in_tx: u64,

    // Cumulative counters (used to compute per-second rates)
    pub xact_commit: u64,
    pub xact_rollback: u64,
    pub blks_read: u64,
    pub blks_hit: u64,
    pub tup_returned: u64,
    pub tup_fetched: u64,
    pub tup_inserted: u64,
    pub tup_updated: u64,
    pub tup_deleted: u64,

    // SQLite: the database file
    pub file_bytes: u64,
    pub free_bytes: u64,
    pub journal_mode: String,
}

/// One computed time-series sample for the 4 dashboard charts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DashboardPoint {
    pub timestamp_ms: u64,
    // Chart 1: Server Sessions
    pub sessions_total: f64,
    pub sessions_active: f64,
    pub sessions_idle: f64,
    pub sessions_idle_in_tx: f64,
    // Chart 2: Transactions per second
    pub commits_per_sec: f64,
    pub rollbacks_per_sec: f64,
    // Chart 3: Tuples In / Out per second
    pub tup_inserted_per_sec: f64,
    pub tup_updated_per_sec: f64,
    pub tup_deleted_per_sec: f64,
    pub tup_fetched_per_sec: f64,
    // Chart 4: Block I/O per second
    pub blks_read_per_sec: f64,
    pub blks_hit_per_sec: f64,
}

/// Rolling history of [`DashboardPoint`]s and the last raw [`MetricsSnapshot`]
/// used to derive per-second rates.
#[derive(Debug, Clone)]
pub struct MetricsHistory {
    max_points: usize,
    prev: Option<MetricsSnapshot>,
    points: VecDeque<DashboardPoint>,
}

impl Default for MetricsHistory {
    fn default() -> Self {
        Self::new(MAX_HISTORY_POINTS)
    }
}

impl MetricsHistory {
    pub fn new(max_points: usize) -> Self {
        Self {
            max_points: max_points.max(1),
            prev: None,
            points: VecDeque::with_capacity(max_points.max(1)),
        }
    }

    pub fn points(&self) -> &VecDeque<DashboardPoint> {
        &self.points
    }

    pub fn latest_snapshot(&self) -> Option<&MetricsSnapshot> {
        self.prev.as_ref()
    }

    pub fn latest_point(&self) -> Option<&DashboardPoint> {
        self.points.back()
    }

    pub fn clear(&mut self) {
        self.prev = None;
        self.points.clear();
    }

    /// Cache hit ratio percentage (`0.0..=100.0`) from the latest cumulative
    /// counters, or `None` if no block reads/hits have occurred yet.
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        let s = self.prev.as_ref()?;
        let total = s.blks_hit.saturating_add(s.blks_read);
        if total == 0 {
            None
        } else {
            Some((s.blks_hit as f64 / total as f64) * 100.0)
        }
    }

    /// Push a new raw [`MetricsSnapshot`] and return the derived [`DashboardPoint`].
    pub fn push(&mut self, snap: MetricsSnapshot) -> &DashboardPoint {
        let point = match &self.prev {
            Some(prev) if snap.timestamp_ms > prev.timestamp_ms => {
                let dt = (snap.timestamp_ms - prev.timestamp_ms) as f64 / 1000.0;
                let rate = |curr: u64, old: u64| -> f64 {
                    if curr >= old && dt > 0.0 {
                        (curr - old) as f64 / dt
                    } else {
                        0.0
                    }
                };
                DashboardPoint {
                    timestamp_ms: snap.timestamp_ms,
                    sessions_total: snap.sessions_total as f64,
                    sessions_active: snap.sessions_active as f64,
                    sessions_idle: snap.sessions_idle as f64,
                    sessions_idle_in_tx: snap.sessions_idle_in_tx as f64,
                    commits_per_sec: rate(snap.xact_commit, prev.xact_commit),
                    rollbacks_per_sec: rate(snap.xact_rollback, prev.xact_rollback),
                    tup_inserted_per_sec: rate(snap.tup_inserted, prev.tup_inserted),
                    tup_updated_per_sec: rate(snap.tup_updated, prev.tup_updated),
                    tup_deleted_per_sec: rate(snap.tup_deleted, prev.tup_deleted),
                    tup_fetched_per_sec: rate(
                        snap.tup_fetched.saturating_add(snap.tup_returned),
                        prev.tup_fetched.saturating_add(prev.tup_returned),
                    ),
                    blks_read_per_sec: rate(snap.blks_read, prev.blks_read),
                    blks_hit_per_sec: rate(snap.blks_hit, prev.blks_hit),
                }
            }
            _ => DashboardPoint {
                timestamp_ms: snap.timestamp_ms,
                sessions_total: snap.sessions_total as f64,
                sessions_active: snap.sessions_active as f64,
                sessions_idle: snap.sessions_idle as f64,
                sessions_idle_in_tx: snap.sessions_idle_in_tx as f64,
                ..DashboardPoint::default()
            },
        };

        self.prev = Some(snap);
        if self.points.len() >= self.max_points {
            self.points.pop_front();
        }
        self.points.push_back(point);
        self.points.back().expect("just pushed")
    }
}

/// One row in the Server Activity -> Locks tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockInfo {
    pub pid: String,
    pub user: String,
    pub database: String,
    pub lock_type: String,
    pub relation: String,
    pub mode: String,
    pub granted: bool,
    pub state: String,
    pub query: String,
}

/// One row in the Server Activity -> Prepared Transactions tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedXactInfo {
    pub xid: String,
    pub gid: String,
    pub prepared_at: String,
    pub owner: String,
    pub database: String,
}

/// One row in the Server Activity -> Configuration tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSetting {
    pub name: String,
    pub setting: String,
    pub unit: String,
    pub category: String,
}

/// A string literal for `kind` (`'` -> `''`, NUL bytes dropped). MySQL
/// also treats a backslash as an escape character, so it is doubled there.
fn sql_literal(kind: DriverKind, s: &str) -> String {
    let mut clean: String = s.chars().filter(|&c| c != '\0').collect();
    if kind == DriverKind::MySql {
        clean = clean.replace('\\', "\\\\");
    }
    format!("'{}'", clean.replace('\'', "''"))
}

/// SQL returning cumulative server metrics and info, optionally scoped to `database`.
pub fn server_stats_sql_for(kind: DriverKind, database: Option<&str>) -> String {
    match kind {
        DriverKind::Postgres => {
            let filter = database
                .filter(|d| !d.is_empty())
                .map(|d| format!(" WHERE datname = {}", sql_literal(kind, d)))
                .unwrap_or_default();
            format!(
                "SELECT \
                 split_part(version(), ' on ', 1) AS version, \
                 COALESCE(EXTRACT(EPOCH FROM (now() - pg_postmaster_start_time()))::bigint, 0) AS uptime_sec, \
                 COALESCE(current_setting('max_connections')::bigint, 0) AS max_connections, \
                 COALESCE(SUM(xact_commit), 0)::bigint AS xact_commit, \
                 COALESCE(SUM(xact_rollback), 0)::bigint AS xact_rollback, \
                 COALESCE(SUM(blks_read), 0)::bigint AS blks_read, \
                 COALESCE(SUM(blks_hit), 0)::bigint AS blks_hit, \
                 COALESCE(SUM(tup_returned), 0)::bigint AS tup_returned, \
                 COALESCE(SUM(tup_fetched), 0)::bigint AS tup_fetched, \
                 COALESCE(SUM(tup_inserted), 0)::bigint AS tup_inserted, \
                 COALESCE(SUM(tup_updated), 0)::bigint AS tup_updated, \
                 COALESCE(SUM(tup_deleted), 0)::bigint AS tup_deleted \
                 FROM pg_stat_database{filter}"
            )
        }
        DriverKind::MySql => {
            "SELECT VERSION() AS version, @@max_connections AS max_connections".into()
        }
        DriverKind::Sqlite => "SELECT sqlite_version() AS version".into(),
        DriverKind::MongoDb => r#"{"serverStatus": 1, "$db": "admin"}"#.into(),
        DriverKind::Redis => "INFO".into(),
        DriverKind::SqlServer => {
            "SELECT @@VERSION AS version, @@MAX_CONNECTIONS AS max_connections".into()
        }
    }
}

/// Additional MySQL status counters query (`SHOW GLOBAL STATUS`).
pub fn mysql_global_status_sql() -> &'static str {
    "SHOW GLOBAL STATUS WHERE Variable_name IN (\
     'Uptime', 'Threads_connected', 'Threads_running', \
     'Com_commit', 'Com_rollback', \
     'Innodb_buffer_pool_reads', 'Innodb_buffer_pool_read_requests', \
     'Innodb_rows_inserted', 'Innodb_rows_updated', 'Innodb_rows_deleted', 'Innodb_rows_read')"
}

/// SQL returning session counts grouped by state, optionally scoped to `database`.
pub fn session_counts_sql_for(kind: DriverKind, database: Option<&str>) -> Option<String> {
    match kind {
        DriverKind::Postgres => {
            let db_filter = database
                .filter(|d| !d.is_empty())
                .map(|d| format!(" AND datname = {}", sql_literal(kind, d)))
                .unwrap_or_default();
            Some(format!(
                "SELECT COALESCE(state, 'other') AS state, COUNT(*)::bigint AS cnt \
                 FROM pg_stat_activity \
                 WHERE backend_type = 'client backend'{db_filter} \
                 GROUP BY COALESCE(state, 'other')"
            ))
        }
        DriverKind::SqlServer => {
            let db_filter = database
                .filter(|d| !d.is_empty())
                .map(|d| format!(" AND DB_NAME(s.database_id) = {}", sql_literal(kind, d)))
                .unwrap_or_default();
            Some(format!(
                "SELECT x.state, COUNT(*) AS cnt FROM (SELECT CASE \
                 WHEN r.session_id IS NOT NULL THEN 'active' \
                 WHEN s.open_transaction_count > 0 THEN 'idle in transaction' \
                 ELSE 'idle' END AS state \
                 FROM sys.dm_exec_sessions s \
                 LEFT JOIN (SELECT DISTINCT session_id FROM sys.dm_exec_requests) r \
                 ON r.session_id = s.session_id \
                 WHERE s.is_user_process = 1{db_filter}) x GROUP BY x.state"
            ))
        }
        DriverKind::MySql | DriverKind::Sqlite | DriverKind::MongoDb | DriverKind::Redis => None,
    }
}

/// SQL Server counters since the server started, as one row. They need `VIEW
/// SERVER STATE`, so they are read apart from [`server_stats_sql_for`].
/// The server keeps no count of rollbacks.
pub fn sqlserver_counters_sql(database: Option<&str>) -> String {
    let db = database.filter(|d| !d.is_empty());
    let literal = |d: &str| sql_literal(DriverKind::SqlServer, d);
    let instance = db.map_or("'_Total'".to_owned(), literal);
    let db_id = db.map_or("NULL".to_owned(), |d| format!("DB_ID({})", literal(d)));
    let counter = |object: &str, name: &str, more: &str| {
        format!(
            "(SELECT TOP 1 cntr_value FROM sys.dm_os_performance_counters \
             WHERE object_name LIKE '%:{object}%' AND counter_name = '{name}'{more})"
        )
    };
    format!(
        "SELECT (SELECT DATEDIFF(second, sqlserver_start_time, GETDATE()) \
         FROM sys.dm_os_sys_info) AS uptime_sec, \
         {} AS xact_commit, {} AS blks_read, {} AS page_lookups, \
         w.ins AS tup_inserted, w.upd AS tup_updated, w.del AS tup_deleted, \
         w.rd AS tup_fetched \
         FROM (SELECT SUM(leaf_insert_count) AS ins, SUM(leaf_update_count) AS upd, \
         SUM(leaf_delete_count + leaf_ghost_count) AS del, \
         SUM(range_scan_count + singleton_lookup_count) AS rd \
         FROM sys.dm_db_index_operational_stats({db_id}, NULL, NULL, NULL) \
         WHERE index_id IN (0, 1)) w",
        counter(
            "Databases",
            "Transactions/sec",
            &format!(" AND instance_name = {instance}")
        ),
        counter("Buffer Manager", "Page reads/sec", ""),
        counter("Buffer Manager", "Page lookups/sec", ""),
    )
}

/// Whether a session in `state` (as [`list_processes_sql_for`] reports it) is
/// running something.
pub fn is_active_state(kind: DriverKind, state: &str) -> bool {
    let is = |names: &[&str]| names.iter().any(|n| state.eq_ignore_ascii_case(n));
    match kind {
        // A command name; `Sleep` waits for the client.
        DriverKind::MySql => !state.is_empty() && !is(&["Sleep", "Daemon"]),
        // The status of the running request, else of the session.
        DriverKind::SqlServer => is(&["running", "runnable", "suspended", "rollback"]),
        _ => is(&["active"]),
    }
}

/// SQL returning active sessions, optionally scoped to `database`.
pub fn list_processes_sql_for(kind: DriverKind, database: Option<&str>) -> String {
    let db = database.filter(|d| !d.is_empty());
    match kind {
        DriverKind::Postgres => {
            let db_filter = db
                .map(|d| format!(" AND datname = {}", sql_literal(kind, d)))
                .unwrap_or_default();
            format!(
                "SELECT pid::text AS id, usename AS \"user\", COALESCE(client_addr::text, 'local') AS host, \
                 datname AS db, COALESCE(state, '') AS state, \
                 COALESCE(EXTRACT(EPOCH FROM (now() - query_start))::bigint, 0) AS time_sec, \
                 COALESCE(query, '') AS info \
                 FROM pg_stat_activity WHERE pid <> pg_backend_pid() AND backend_type = 'client backend'{db_filter} \
                 ORDER BY query_start NULLS LAST"
            )
        }
        DriverKind::MySql => match db {
            Some(d) => format!(
                "SELECT CAST(ID AS CHAR) AS id, USER AS user, HOST AS host, DB AS db, \
                 COMMAND AS state, TIME AS time_sec, COALESCE(INFO, '') AS info \
                 FROM information_schema.PROCESSLIST \
                 WHERE DB = {} \
                 ORDER BY TIME DESC",
                sql_literal(kind, d)
            ),
            None => "SHOW FULL PROCESSLIST".into(),
        },
        DriverKind::Sqlite => "PRAGMA database_list".into(),
        DriverKind::MongoDb | DriverKind::Redis => crate::admin::list_processes_sql(kind).into(),
        DriverKind::SqlServer => {
            let db_filter = db
                .map(|d| {
                    format!(
                        " AND DB_NAME(COALESCE(r.database_id, s.database_id)) = {}",
                        sql_literal(kind, d)
                    )
                })
                .unwrap_or_default();
            format!(
                "SELECT CAST(s.session_id AS varchar(20)) AS id, s.login_name AS [user], \
                 COALESCE(s.host_name, '') AS host, DB_NAME(COALESCE(r.database_id, s.database_id)) AS db, \
                 COALESCE(r.status, s.status) AS state, \
                 COALESCE(r.total_elapsed_time / 1000, CASE WHEN s.last_request_start_time > '19010101' THEN DATEDIFF(second, s.last_request_start_time, GETDATE()) ELSE 0 END) AS time_sec, \
                 COALESCE(t.text, '') AS info \
                 FROM sys.dm_exec_sessions s \
                 LEFT JOIN sys.dm_exec_requests r ON r.session_id = s.session_id \
                 OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t \
                 WHERE s.is_user_process = 1 AND s.session_id <> @@SPID{db_filter} \
                 ORDER BY time_sec DESC"
            )
        }
    }
}

/// SQL returning active/waiting locks, optionally scoped to `database`.
pub fn locks_sql_for(kind: DriverKind, database: Option<&str>) -> Option<String> {
    let db = database.filter(|d| !d.is_empty());
    match kind {
        DriverKind::Postgres => {
            let db_filter = db
                .map(|d| {
                    // Row-lock waits are `transactionid` locks with no database:
                    // match them by the session's database instead.
                    format!(
                        " AND COALESCE(d.datname, a.datname) = {}",
                        sql_literal(kind, d)
                    )
                })
                .unwrap_or_default();
            Some(format!(
                "SELECT l.pid::text AS pid, \
                 COALESCE(a.usename, '') AS \"user\", \
                 COALESCE(d.datname, a.datname, '') AS db, \
                 l.locktype AS lock_type, \
                 COALESCE(c.relname, l.relation::text, '') AS relation, \
                 l.mode AS mode, \
                 l.granted AS granted, \
                 COALESCE(a.state, '') AS state, \
                 COALESCE(a.query, '') AS query \
                 FROM pg_locks l \
                 LEFT JOIN pg_stat_activity a ON a.pid = l.pid \
                 LEFT JOIN pg_database d ON d.oid = l.database \
                 LEFT JOIN pg_class c ON c.oid = l.relation \
                 WHERE l.pid <> pg_backend_pid(){db_filter} \
                 ORDER BY l.granted ASC, l.pid ASC \
                 LIMIT 200"
            ))
        }
        DriverKind::MySql => {
            let db_filter = db
                .map(|d| format!(" WHERE l.OBJECT_SCHEMA = {}", sql_literal(kind, d)))
                .unwrap_or_default();
            Some(format!(
                "SELECT CAST(t.PROCESSLIST_ID AS CHAR) AS pid, \
                 COALESCE(t.PROCESSLIST_USER, '') AS user, \
                 l.OBJECT_SCHEMA AS db, \
                 l.LOCK_TYPE AS lock_type, \
                 COALESCE(l.OBJECT_NAME, '') AS relation, \
                 l.LOCK_MODE AS mode, \
                 (l.LOCK_STATUS = 'GRANTED') AS granted, \
                 l.LOCK_STATUS AS state, \
                 COALESCE(t.PROCESSLIST_INFO, l.LOCK_DATA, '') AS query \
                 FROM performance_schema.data_locks l \
                 LEFT JOIN performance_schema.threads t ON t.THREAD_ID = l.THREAD_ID{db_filter} \
                 ORDER BY granted ASC \
                 LIMIT 200"
            ))
        }
        DriverKind::SqlServer => {
            let db_filter = db
                .map(|d| {
                    format!(
                        " AND l.resource_database_id = DB_ID({})",
                        sql_literal(kind, d)
                    )
                })
                .unwrap_or_default();
            // Every session holds a shared lock on its database: left out.
            Some(format!(
                "SELECT TOP 200 CAST(l.request_session_id AS varchar(20)) AS pid, \
                 COALESCE(s.login_name, '') AS [user], \
                 COALESCE(DB_NAME(l.resource_database_id), '') AS db, \
                 l.resource_type AS lock_type, \
                 COALESCE(CASE WHEN l.resource_type = 'OBJECT' THEN \
                 OBJECT_NAME(CAST(l.resource_associated_entity_id AS int), l.resource_database_id) \
                 ELSE OBJECT_NAME(p.object_id, l.resource_database_id) END, '') AS relation, \
                 l.request_mode AS mode, \
                 CASE WHEN l.request_status = 'GRANT' THEN 1 ELSE 0 END AS granted, \
                 l.request_status AS state, \
                 COALESCE(t.text, '') AS query \
                 FROM sys.dm_tran_locks l \
                 LEFT JOIN sys.dm_exec_sessions s ON s.session_id = l.request_session_id \
                 LEFT JOIN sys.dm_exec_requests r ON r.session_id = l.request_session_id \
                 AND r.request_id = l.request_request_id \
                 LEFT JOIN sys.partitions p ON p.hobt_id = l.resource_associated_entity_id \
                 AND l.resource_database_id = DB_ID() \
                 OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t \
                 WHERE l.resource_type <> 'DATABASE' AND l.request_session_id <> @@SPID{db_filter} \
                 ORDER BY granted, l.request_session_id"
            ))
        }
        DriverKind::Sqlite | DriverKind::MongoDb | DriverKind::Redis => None,
    }
}

/// SQL returning prepared transactions, optionally scoped to `database`.
pub fn prepared_xacts_sql_for(kind: DriverKind, database: Option<&str>) -> Option<String> {
    let db = database.filter(|d| !d.is_empty());
    match kind {
        DriverKind::Postgres => {
            let db_filter = db
                .map(|d| format!(" WHERE database = {}", sql_literal(kind, d)))
                .unwrap_or_default();
            Some(format!(
                "SELECT transaction::text AS xid, \
                 gid, \
                 prepared::text AS prepared_at, \
                 owner, \
                 database \
                 FROM pg_prepared_xacts{db_filter} \
                 ORDER BY prepared DESC \
                 LIMIT 200"
            ))
        }
        DriverKind::MySql => Some("XA RECOVER".into()),
        // Distributed transactions waiting for their coordinator.
        DriverKind::SqlServer => Some(
            "SELECT TOP 200 CAST(transaction_id AS varchar(20)) AS xid, \
             COALESCE(CAST(transaction_uow AS varchar(40)), name) AS gid, \
             CONVERT(varchar(23), transaction_begin_time, 121) AS prepared_at, \
             '' AS owner, '' AS [database] \
             FROM sys.dm_tran_active_transactions WHERE dtc_state = 2 \
             ORDER BY transaction_begin_time DESC"
                .into(),
        ),
        DriverKind::Sqlite | DriverKind::MongoDb | DriverKind::Redis => None,
    }
}

/// SQL returning server configuration parameters.
pub fn configuration_sql(kind: DriverKind) -> Option<&'static str> {
    match kind {
        DriverKind::Postgres => Some(
            "SELECT name, setting, COALESCE(unit, '') AS unit, category \
             FROM pg_settings \
             ORDER BY category, name",
        ),
        DriverKind::MySql => Some("SHOW GLOBAL VARIABLES"),
        DriverKind::SqlServer => Some(
            "SELECT name, CAST(value_in_use AS nvarchar(200)) AS setting, '' AS unit, '' AS category \
             FROM sys.configurations ORDER BY name",
        ),
        DriverKind::Sqlite | DriverKind::MongoDb | DriverKind::Redis => None,
    }
}

/// Format an uptime in seconds into a compact human-readable duration
/// (e.g. `"4d 12h 30m"`, `"2h 15m"`, `"45s"`).
pub fn format_uptime(secs: u64) -> String {
    if secs < 60 {
        return format!("{secs}s");
    }
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        let rem = secs % 60;
        format!("{mins}m {rem}s")
    }
}

/// Format a per-second rate or count compactly (`"0"`, `"12.4"`, `"1.5k"`, `"2.3M"`).
pub fn format_rate(v: f64) -> String {
    if !v.is_finite() || v <= 0.0 {
        return "0".to_owned();
    }
    if v >= 1_000_000.0 {
        format!("{:.1}M", v / 1_000_000.0)
    } else if v >= 1_000.0 {
        format!("{:.1}k", v / 1_000.0)
    } else if v >= 100.0 || (v - v.round()).abs() < 0.05 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

/// Apply `(state, count)` pairs from PostgreSQL `session_counts_sql` into `snap`.
pub fn apply_pg_session_counts<'a, I>(snap: &mut MetricsSnapshot, rows: I)
where
    I: IntoIterator<Item = (&'a str, u64)>,
{
    let mut total = 0u64;
    let mut active = 0u64;
    let mut idle = 0u64;
    let mut idle_in_tx = 0u64;
    for (state, cnt) in rows {
        total = total.saturating_add(cnt);
        match state {
            "active" => active = active.saturating_add(cnt),
            "idle" => idle = idle.saturating_add(cnt),
            "idle in transaction" | "idle in transaction (aborted)" => {
                idle_in_tx = idle_in_tx.saturating_add(cnt);
            }
            _ => {}
        }
    }
    snap.sessions_total = total;
    snap.sessions_active = active;
    snap.sessions_idle = idle;
    snap.sessions_idle_in_tx = idle_in_tx;
}

/// Apply `(Variable_name, Value)` pairs from MySQL `SHOW GLOBAL STATUS` into `snap`.
pub fn apply_mysql_status<'a, I>(snap: &mut MetricsSnapshot, rows: I)
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut read_requests = 0u64;
    for (k, v) in rows {
        let num = v.trim().parse::<u64>().unwrap_or(0);
        match k {
            "Uptime" => snap.uptime_sec = num,
            "Threads_connected" => snap.sessions_total = num,
            "Threads_running" => snap.sessions_active = num,
            "Com_commit" => snap.xact_commit = num,
            "Com_rollback" => snap.xact_rollback = num,
            "Innodb_buffer_pool_reads" => snap.blks_read = num,
            "Innodb_buffer_pool_read_requests" => read_requests = num,
            "Innodb_rows_inserted" => snap.tup_inserted = num,
            "Innodb_rows_updated" => snap.tup_updated = num,
            "Innodb_rows_deleted" => snap.tup_deleted = num,
            "Innodb_rows_read" => snap.tup_fetched = num,
            _ => {}
        }
    }
    snap.sessions_idle = snap.sessions_total.saturating_sub(snap.sessions_active);
    // Read requests count every logical read, including the ones that had to
    // go to disk: the buffer-pool hits are the rest.
    snap.blks_hit = read_requests.saturating_sub(snap.blks_read);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(
        ts: u64,
        commits: u64,
        rollbacks: u64,
        blks_hit: u64,
        blks_read: u64,
    ) -> MetricsSnapshot {
        MetricsSnapshot {
            timestamp_ms: ts,
            version: "PostgreSQL 17.2".into(),
            uptime_sec: 3600,
            max_connections: 100,
            sessions_total: 10,
            sessions_active: 3,
            sessions_idle: 6,
            sessions_idle_in_tx: 1,
            xact_commit: commits,
            xact_rollback: rollbacks,
            blks_read,
            blks_hit,
            tup_returned: 1000,
            tup_fetched: 500,
            file_bytes: 0,
            free_bytes: 0,
            journal_mode: String::new(),
            tup_inserted: 100,
            tup_updated: 50,
            tup_deleted: 10,
        }
    }

    #[test]
    fn history_computes_rates_and_caps_capacity() {
        let mut h = MetricsHistory::new(3);
        let p1 = h.push(snap(1_000, 100, 2, 900, 100)).clone();
        assert_eq!(p1.commits_per_sec, 0.0);
        assert_eq!(p1.sessions_total, 10.0);
        assert_eq!(p1.sessions_active, 3.0);

        // +2 seconds: +200 commits => 100/s, +4 rollbacks => 2/s
        let p2 = h.push(snap(3_000, 300, 6, 1100, 120)).clone();
        assert!((p2.commits_per_sec - 100.0).abs() < 1e-6);
        assert!((p2.rollbacks_per_sec - 2.0).abs() < 1e-6);
        assert!((p2.blks_hit_per_sec - 100.0).abs() < 1e-6);
        assert!((p2.blks_read_per_sec - 10.0).abs() < 1e-6);

        // Counter reset (e.g. stats reset) must not underflow
        let p3 = h.push(snap(5_000, 50, 0, 10, 0)).clone();
        assert_eq!(p3.commits_per_sec, 0.0);
        assert_eq!(p3.rollbacks_per_sec, 0.0);

        // Capacity cap
        h.push(snap(7_000, 70, 0, 20, 0));
        assert_eq!(h.points().len(), 3);
        assert_eq!(h.points().front().unwrap().timestamp_ms, 3_000);
    }

    #[test]
    fn cache_hit_ratio_handles_zero_and_normal() {
        let mut h = MetricsHistory::default();
        assert_eq!(h.cache_hit_ratio(), None);

        h.push(snap(1_000, 0, 0, 0, 0));
        assert_eq!(h.cache_hit_ratio(), None);

        h.push(snap(2_000, 0, 0, 990, 10));
        let ratio = h.cache_hit_ratio().unwrap();
        assert!((ratio - 99.0).abs() < 1e-6);
    }

    #[test]
    fn apply_pg_session_counts_groups_states() {
        let mut s = MetricsSnapshot::default();
        apply_pg_session_counts(
            &mut s,
            [
                ("active", 4),
                ("idle", 10),
                ("idle in transaction", 2),
                ("idle in transaction (aborted)", 1),
                ("other", 3),
            ],
        );
        assert_eq!(s.sessions_total, 20);
        assert_eq!(s.sessions_active, 4);
        assert_eq!(s.sessions_idle, 10);
        assert_eq!(s.sessions_idle_in_tx, 3);
    }

    #[test]
    fn apply_mysql_status_parses_counters() {
        let mut s = MetricsSnapshot::default();
        apply_mysql_status(
            &mut s,
            [
                ("Uptime", "7260"),
                ("Threads_connected", "12"),
                ("Threads_running", "3"),
                ("Com_commit", "450"),
                ("Com_rollback", "5"),
                ("Questions", "1200"),
                ("Innodb_buffer_pool_reads", "100"),
                ("Innodb_buffer_pool_read_requests", "9900"),
                ("Innodb_rows_inserted", "10"),
                ("Innodb_rows_updated", "20"),
                ("Innodb_rows_deleted", "3"),
                ("Innodb_rows_read", "500"),
            ],
        );
        assert_eq!(s.uptime_sec, 7260);
        assert_eq!(s.sessions_total, 12);
        assert_eq!(s.sessions_active, 3);
        assert_eq!(s.sessions_idle, 9);
        assert_eq!(s.xact_commit, 450);
        assert_eq!(s.xact_rollback, 5);
        assert_eq!(s.blks_read, 100);
        assert_eq!(s.blks_hit, 9800);
        assert_eq!(s.tup_inserted, 10);
        assert_eq!(s.tup_updated, 20);
        assert_eq!(s.tup_deleted, 3);
        assert_eq!(s.tup_fetched, 500);
    }

    #[test]
    fn formatters_produce_readable_strings() {
        assert_eq!(format_uptime(45), "45s");
        assert_eq!(format_uptime(125), "2m 5s");
        assert_eq!(format_uptime(7260), "2h 1m");
        assert_eq!(format_uptime(90_000), "1d 1h 0m");

        assert_eq!(format_rate(0.0), "0");
        assert_eq!(format_rate(-1.0), "0");
        assert_eq!(format_rate(3.46), "3.5");
        assert_eq!(format_rate(150.2), "150");
        assert_eq!(format_rate(2_500.0), "2.5k");
        assert_eq!(format_rate(1_250_000.0), "1.2M");
    }

    #[test]
    fn sql_builders_cover_all_drivers() {
        for kind in [DriverKind::Postgres, DriverKind::MySql, DriverKind::Sqlite] {
            assert!(!server_stats_sql_for(kind, None).is_empty());
        }
        assert!(session_counts_sql_for(DriverKind::Postgres, None).is_some());
        assert!(locks_sql_for(DriverKind::Postgres, None).is_some());
        assert!(locks_sql_for(DriverKind::MySql, None).is_some());
        assert!(locks_sql_for(DriverKind::Sqlite, None).is_none());
        assert!(prepared_xacts_sql_for(DriverKind::Postgres, None).is_some());
        assert!(configuration_sql(DriverKind::Postgres).is_some());
        assert!(configuration_sql(DriverKind::MySql).is_some());

        let pg_stats = server_stats_sql_for(DriverKind::Postgres, Some("app'db"));
        assert!(pg_stats.contains("WHERE datname = 'app''db'"));
        let pg_sess = session_counts_sql_for(DriverKind::Postgres, Some("mydb")).unwrap();
        assert!(pg_sess.contains("AND datname = 'mydb'"));
        let pg_locks = locks_sql_for(DriverKind::Postgres, Some("mydb")).unwrap();
        assert!(pg_locks.contains("AND COALESCE(d.datname, a.datname) = 'mydb'"));
        let pg_xact = prepared_xacts_sql_for(DriverKind::Postgres, Some("mydb")).unwrap();
        assert!(pg_xact.contains("WHERE database = 'mydb'"));
        let my_proc = list_processes_sql_for(DriverKind::MySql, Some("shop"));
        assert!(my_proc.contains("WHERE DB = 'shop'"));
        let my_proc = list_processes_sql_for(DriverKind::MySql, Some(r"a\'b"));
        assert!(my_proc.contains(r"WHERE DB = 'a\\''b'"), "{my_proc}");
        let my_locks = locks_sql_for(DriverKind::MySql, None).unwrap();
        assert!(my_locks.contains("PROCESSLIST_ID"));
    }
}
