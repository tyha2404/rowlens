//! S15 — Server Administration: process monitor, kill query/connection,
//! server metrics, and backup/restore command builders.
//!
//! Nothing here builds SQL or shell text from untrusted strings:
//!
//! * kill statements take a numeric process id ([`parse_process_id`] turns the
//!   `id` column of [`list_processes_sql`] into one, rejecting anything that is
//!   not plain digits);
//! * backup commands are a program plus an argument vector plus environment
//!   variables ([`BackupCommand`]), meant for `std::process::Command` — never
//!   for a shell. Passwords go in the environment (`PGPASSWORD`, `MYSQL_PWD`),
//!   never on the command line where other users could see them in `ps`.

use rowlens_core::{ConnectionConfig, DriverKind, Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub id: String,
    pub user: String,
    pub host: String,
    pub db: Option<String>,
    pub state: String,
    pub time_sec: u64,
    pub info: String,
}

impl ProcessInfo {
    /// The process id as a number, for [`kill_query_sql`] / [`kill_connection_sql`].
    pub fn numeric_id(&self) -> Result<u64> {
        parse_process_id(&self.id)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackupFormat {
    /// PostgreSQL custom archive (`--format=custom`), MySQL SQL file, or SQLite `.backup`.
    #[default]
    Custom,
    /// PostgreSQL directory format (`--format=directory`, required for `--jobs`),
    /// or `mydumper` directory output for MySQL when `prefer_mydumper` is set.
    Directory,
    /// Plain SQL script (`--format=plain` on PostgreSQL, `.sql` on MySQL).
    PlainSql,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DumpContent {
    #[default]
    StructureAndData,
    StructureOnly,
    DataOnly,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupOptions {
    pub format: BackupFormat,
    /// What to include in the dump (structure+data, structure only, or data only).
    pub content: DumpContent,
    /// Parallel worker count (`pg_dump --jobs=N` in `Directory` format,
    /// `mydumper --threads=N`). `0` or `1` runs single-threaded.
    pub jobs: u16,
    /// Enable compression (`pg_dump --compress=zstd`, `mysqldump --compress`,
    /// `mydumper --compress`).
    pub compress: bool,
    /// If non-empty, dump only these tables (`schema.table` or `table`).
    pub include_tables: Vec<String>,
    /// Tables to exclude (`schema.table` or `table`).
    pub exclude_tables: Vec<String>,
    /// Use `mydumper` instead of `mysqldump` when dumping MySQL in `Directory` mode.
    pub prefer_mydumper: bool,
}

impl BackupOptions {
    /// Preset for large databases: directory format, parallel jobs and compression.
    pub fn fast_parallel(jobs: u16) -> Self {
        Self {
            format: BackupFormat::Directory,
            content: DumpContent::StructureAndData,
            jobs: jobs.max(1),
            compress: true,
            include_tables: Vec::new(),
            exclude_tables: Vec::new(),
            prefer_mydumper: true,
        }
    }
}

/// An external program invocation: run it with
/// `Command::new(program).args(&args).envs(env.iter().cloned())`, never
/// through a shell.
#[derive(Clone, PartialEq, Eq)]
pub struct BackupCommand {
    pub program: &'static str,
    pub args: Vec<String>,
    /// Extra environment variables (credentials live here, not in `args`).
    pub env: Vec<(String, String)>,
}

impl std::fmt::Debug for BackupCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print passwords in logs.
        let env: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(k, v)| {
                let hidden = k.contains("PWD") || k.contains("PASSWORD");
                (k.as_str(), if hidden { "***" } else { v.as_str() })
            })
            .collect();
        f.debug_struct("BackupCommand")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env", &env)
            .finish()
    }
}

pub fn list_processes_sql(kind: DriverKind) -> &'static str {
    match kind {
        DriverKind::Postgres => {
            "SELECT pid::text AS id, usename AS \"user\", COALESCE(client_addr::text, 'local') AS host, \
             datname AS db, COALESCE(state, '') AS state, \
             COALESCE(EXTRACT(EPOCH FROM (now() - query_start))::bigint, 0) AS time_sec, \
             COALESCE(query, '') AS info \
             FROM pg_stat_activity WHERE pid <> pg_backend_pid() AND backend_type = 'client backend' \
             ORDER BY query_start NULLS LAST"
        }
        DriverKind::MySql => "SHOW FULL PROCESSLIST",
        DriverKind::Sqlite => "PRAGMA database_list",
        DriverKind::SqlServer => {
            "SELECT CAST(s.session_id AS varchar(20)) AS id, s.login_name AS [user], \
             COALESCE(s.host_name, '') AS host, DB_NAME(COALESCE(r.database_id, s.database_id)) AS db, \
             COALESCE(r.status, s.status) AS state, \
             COALESCE(r.total_elapsed_time / 1000, CASE WHEN s.last_request_start_time > '19010101' THEN DATEDIFF(second, s.last_request_start_time, GETDATE()) ELSE 0 END) AS time_sec, \
             COALESCE(t.text, '') AS info \
             FROM sys.dm_exec_sessions s \
             LEFT JOIN sys.dm_exec_requests r ON r.session_id = s.session_id \
             OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t \
             WHERE s.is_user_process = 1 AND s.session_id <> @@SPID \
             ORDER BY time_sec DESC"
        }
        DriverKind::MongoDb => r#"{"currentOp": 1, "$all": false, "$db": "admin"}"#,
        DriverKind::Redis => "CLIENT LIST",
    }
}

/// Who waits for whom: rows of `(waiting_id, blocking_id)`, both as text.
///
/// * PostgreSQL: `pg_blocking_pids()` (row locks, table locks, and the lock
///   queue behind a waiting `ALTER TABLE`).
/// * MySQL 8 / MariaDB with the `sys` schema: InnoDB row-lock waits and
///   metadata-lock waits (what `ALTER TABLE` queues on). Without `sys` or the
///   privileges, the query fails and the monitor just shows no tree.
pub fn blocking_pairs_sql(kind: DriverKind) -> Option<&'static str> {
    match kind {
        DriverKind::Postgres => Some(
            "SELECT pid::text AS waiting, unnest(pg_blocking_pids(pid))::text AS blocking \
             FROM pg_stat_activity WHERE cardinality(pg_blocking_pids(pid)) > 0",
        ),
        DriverKind::MySql => Some(
            "SELECT CAST(waiting_pid AS CHAR) AS waiting, CAST(blocking_pid AS CHAR) AS blocking \
             FROM sys.innodb_lock_waits \
             UNION \
             SELECT CAST(waiting_pid AS CHAR), CAST(blocking_pid AS CHAR) \
             FROM sys.schema_table_lock_waits",
        ),
        DriverKind::SqlServer => Some(
            "SELECT CAST(session_id AS varchar(20)) AS waiting, \
             CAST(blocking_session_id AS varchar(20)) AS blocking \
             FROM sys.dm_exec_requests WHERE blocking_session_id > 0",
        ),
        DriverKind::Sqlite | DriverKind::MongoDb | DriverKind::Redis => None,
    }
}

/// One line of the blocking view: a process, how deep in a chain it sits,
/// and how many sessions wait on it directly or indirectly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockingRow {
    /// Index into the process list.
    pub index: usize,
    /// 0 for a head blocker or an unrelated session; 1 for a session it
    /// blocks directly, and so on.
    pub depth: usize,
    /// Ids this session waits for.
    pub blocked_by: Vec<String>,
    /// Sessions waiting behind this one, directly or not.
    pub blocking_count: usize,
}

/// Order `processes` as a blocking tree: each head blocker (blocks others,
/// waits for nobody) first with the sessions queued behind it indented
/// below, then the remaining sessions in their original order. A wait cycle
/// (deadlock) has no head, so its first member is shown as one.
pub fn blocking_tree(processes: &[ProcessInfo], pairs: &[(String, String)]) -> Vec<BlockingRow> {
    use std::collections::{HashMap, HashSet};

    let ix_of: HashMap<&str, usize> = processes
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();
    let mut waits_for: HashMap<usize, Vec<String>> = HashMap::new();
    let mut blocks: HashMap<usize, Vec<usize>> = HashMap::new();
    for (waiting, blocking) in pairs {
        let (Some(&w), Some(&b)) = (ix_of.get(waiting.as_str()), ix_of.get(blocking.as_str()))
        else {
            continue;
        };
        if w == b {
            continue;
        }
        let list = waits_for.entry(w).or_default();
        if !list.contains(blocking) {
            list.push(blocking.clone());
            blocks.entry(b).or_default().push(w);
        }
    }
    for children in blocks.values_mut() {
        children.sort_unstable();
    }

    fn reach(start: usize, blocks: &HashMap<usize, Vec<usize>>) -> usize {
        let mut seen = HashSet::from([start]);
        let mut stack = vec![start];
        while let Some(n) = stack.pop() {
            for &c in blocks.get(&n).into_iter().flatten() {
                if seen.insert(c) {
                    stack.push(c);
                }
            }
        }
        seen.len() - 1
    }

    let mut out = Vec::with_capacity(processes.len());
    let mut placed = vec![false; processes.len()];
    let visit = |root: usize, out: &mut Vec<BlockingRow>, placed: &mut [bool]| {
        let mut stack = vec![(root, 0usize)];
        while let Some((n, depth)) = stack.pop() {
            if placed[n] {
                continue;
            }
            placed[n] = true;
            out.push(BlockingRow {
                index: n,
                depth,
                blocked_by: waits_for.get(&n).cloned().unwrap_or_default(),
                blocking_count: reach(n, &blocks),
            });
            for &c in blocks.get(&n).into_iter().flatten().rev() {
                stack.push((c, depth + 1));
            }
        }
    };
    // Head blockers, most sessions queued behind them first.
    let mut heads: Vec<usize> = (0..processes.len())
        .filter(|i| blocks.contains_key(i) && !waits_for.contains_key(i))
        .collect();
    heads.sort_by_key(|&i| (std::cmp::Reverse(reach(i, &blocks)), i));
    for h in heads {
        visit(h, &mut out, &mut placed);
    }
    // Cycles (deadlocks) have no head.
    for i in 0..processes.len() {
        if !placed[i] && blocks.contains_key(&i) {
            visit(i, &mut out, &mut placed);
        }
    }
    for i in 0..processes.len() {
        if !placed[i] {
            visit(i, &mut out, &mut placed);
        }
    }
    out
}

/// Parse a process id shown by [`list_processes_sql`]: ASCII digits only
/// (surrounding whitespace allowed), so it can never smuggle SQL into a kill
/// statement.
pub fn parse_process_id(id: &str) -> Result<u64> {
    let id = id.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Config(format!("invalid process id: {id:?}")));
    }
    id.parse()
        .map_err(|_| Error::Config(format!("invalid process id: {id:?}")))
}

/// Statement cancelling the query currently run by `process_id`.
pub fn kill_query_sql(kind: DriverKind, process_id: u64) -> Option<String> {
    match kind {
        DriverKind::Postgres => Some(format!("SELECT pg_cancel_backend({process_id})")),
        DriverKind::MySql => Some(format!("KILL QUERY {process_id}")),
        // SQL Server can only kill the whole session.
        DriverKind::Sqlite | DriverKind::SqlServer | DriverKind::Redis => None,
        DriverKind::MongoDb => Some(format!(
            "{{\"killOp\": 1, \"op\": {process_id}, \"$db\": \"admin\"}}"
        )),
    }
}

/// Statement terminating the session `process_id`.
pub fn kill_connection_sql(kind: DriverKind, process_id: u64) -> Option<String> {
    match kind {
        DriverKind::Postgres => Some(format!("SELECT pg_terminate_backend({process_id})")),
        DriverKind::MySql => Some(format!("KILL {process_id}")),
        DriverKind::SqlServer => Some(format!("KILL {process_id}")),
        DriverKind::Redis => Some(format!("CLIENT KILL ID {process_id}")),
        DriverKind::Sqlite | DriverKind::MongoDb => None,
    }
}

/// Build the command that backs up the database of `config` into
/// `output_path` with default options.
///
/// See [`build_backup_command_with_options`] for parallel directory dumps,
/// compression and table exclusions.
pub fn build_backup_command(config: &ConnectionConfig, output_path: &str) -> Result<BackupCommand> {
    build_backup_command_with_options(config, output_path, &BackupOptions::default())
}

/// Build the command that backs up the database of `config` into
/// `output_path` using `options`.
///
/// * PostgreSQL: `pg_dump --format=custom|directory|plain [--jobs=N]
///   [--compress=zstd] [--exclude-table=T] --file=OUT --host=H --port=P
///   --username=U --no-password --dbname=dbname='DB'` with `PGPASSWORD` (and
///   `PGSSLMODE`) in the environment.
/// * MySQL:
///   - `mysqldump --single-transaction --quick --hex-blob --no-tablespaces
///     [--compress] [--ignore-table=db.T] --result-file=OUT ...` with `MYSQL_PWD`;
///   - or `mydumper` when `options.format == BackupFormat::Directory &&
///     options.prefer_mydumper` (supports `--threads=N` and `--compress`).
/// * SQLite: `sqlite3 DB_PATH '.backup "OUT"'`.
///
/// Through an SSH tunnel (`socket_override`), host and port point at the
/// local end of the tunnel.
struct BackupEndpoint<'a> {
    database: &'a str,
    host: Option<String>,
    port: Option<u16>,
    user: Option<&'a str>,
    password: Option<&'a str>,
    ssl_mode: &'a str,
}

fn push_connection_flags(args: &mut Vec<String>, ep: &BackupEndpoint<'_>, user_flag: &str) {
    if let Some(host) = &ep.host {
        args.push(format!("--host={host}"));
    }
    if let Some(port) = ep.port {
        args.push(format!("--port={port}"));
    }
    if let Some(user) = ep.user {
        args.push(format!("{user_flag}={user}"));
    }
}

fn qualify_mysql_table(database: &str, table: &str) -> String {
    if table.contains('.') {
        table.to_string()
    } else {
        format!("{database}.{table}")
    }
}

fn postgres_backup_command(
    ep: &BackupEndpoint<'_>,
    output_path: &str,
    options: &BackupOptions,
) -> BackupCommand {
    let fmt_flag = match options.format {
        BackupFormat::Custom => "--format=custom",
        BackupFormat::Directory => "--format=directory",
        BackupFormat::PlainSql => "--format=plain",
    };
    let mut args = vec![fmt_flag.to_string(), format!("--file={output_path}")];
    match options.content {
        DumpContent::StructureAndData => {}
        DumpContent::StructureOnly => args.push("--schema-only".to_string()),
        DumpContent::DataOnly => args.push("--data-only".to_string()),
    }
    if options.format == BackupFormat::Directory && options.jobs > 1 {
        args.push(format!("--jobs={}", options.jobs));
    }
    if options.compress {
        args.push("--compress=zstd".to_string());
    }
    for table in options.include_tables.iter().filter(|t| !t.is_empty()) {
        args.push(format!("--table={table}"));
    }
    for table in options.exclude_tables.iter().filter(|t| !t.is_empty()) {
        args.push(format!("--exclude-table={table}"));
    }
    push_connection_flags(&mut args, ep, "--username");
    // Fail instead of waiting for a password prompt nobody can answer.
    args.push("--no-password".to_string());
    args.push(format!("--dbname=dbname={}", conninfo_quote(ep.database)));

    let mut env = Vec::new();
    if let Some(password) = ep.password {
        env.push(("PGPASSWORD".to_string(), password.to_string()));
    }
    env.push(("PGSSLMODE".to_string(), ep.ssl_mode.to_string()));
    BackupCommand {
        program: "pg_dump",
        args,
        env,
    }
}

fn mysql_backup_command(
    ep: &BackupEndpoint<'_>,
    output_path: &str,
    options: &BackupOptions,
) -> BackupCommand {
    let env = ep
        .password
        .map(|p| vec![("MYSQL_PWD".to_string(), p.to_string())])
        .unwrap_or_default();

    if options.format == BackupFormat::Directory && options.prefer_mydumper {
        let mut args = vec![
            format!("--database={}", ep.database),
            format!("--outputdir={output_path}"),
        ];
        match options.content {
            DumpContent::StructureAndData => {}
            DumpContent::StructureOnly => args.push("--no-data".to_string()),
            DumpContent::DataOnly => args.push("--no-schemas".to_string()),
        }
        if options.jobs > 1 {
            args.push(format!("--threads={}", options.jobs));
        }
        if options.compress {
            args.push("--compress".to_string());
        }
        let list: Vec<String> = options
            .include_tables
            .iter()
            .filter(|t| !t.is_empty())
            .map(|t| qualify_mysql_table(ep.database, t))
            .collect();
        if !list.is_empty() {
            args.push(format!("--tables-list={}", list.join(",")));
        }
        push_connection_flags(&mut args, ep, "--user");
        return BackupCommand {
            program: "mydumper",
            args,
            env,
        };
    }

    let mut args = vec![
        "--single-transaction".to_string(),
        // Stream rows instead of buffering the entire table in memory.
        "--quick".to_string(),
        "--hex-blob".to_string(),
        // Tablespace info needs the PROCESS privilege most users lack.
        "--no-tablespaces".to_string(),
        format!("--result-file={output_path}"),
    ];
    match options.content {
        DumpContent::StructureAndData => {}
        DumpContent::StructureOnly => args.push("--no-data".to_string()),
        DumpContent::DataOnly => args.push("--no-create-info".to_string()),
    }
    if options.compress {
        args.push("--compress".to_string());
    }
    for table in options.exclude_tables.iter().filter(|t| !t.is_empty()) {
        let qualified = qualify_mysql_table(ep.database, table);
        args.push(format!("--ignore-table={qualified}"));
    }
    push_connection_flags(&mut args, ep, "--user");
    args.push("--protocol=TCP".to_string());
    args.push("--".to_string());
    args.push(ep.database.to_string());
    for table in options.include_tables.iter().filter(|t| !t.is_empty()) {
        let bare = table.rsplit('.').next().unwrap_or(table);
        args.push(bare.to_string());
    }
    BackupCommand {
        program: "mysqldump",
        args,
        env,
    }
}

fn sqlite_backup_command(database: &str, output_path: &str) -> BackupCommand {
    let db_arg = if database.starts_with('-') {
        format!("./{database}")
    } else {
        database.to_string()
    };
    BackupCommand {
        program: "sqlite3",
        args: vec![
            db_arg,
            format!(".backup {}", sqlite_shell_quote(output_path)),
        ],
        env: Vec::new(),
    }
}

pub fn build_backup_command_with_options(
    config: &ConnectionConfig,
    output_path: &str,
    options: &BackupOptions,
) -> Result<BackupCommand> {
    let database = config
        .database
        .as_deref()
        .filter(|d| !d.is_empty())
        .ok_or_else(|| Error::Config("no database to back up".into()))?;
    if output_path.is_empty() {
        return Err(Error::Config("no output file given".into()));
    }
    reject_control_chars("database name", database)?;
    reject_control_chars("output path", output_path)?;
    for table in &options.include_tables {
        reject_control_chars("include table", table)?;
    }
    for table in &options.exclude_tables {
        reject_control_chars("exclude table", table)?;
    }

    let (host, port) = match config.socket_override {
        Some(addr) => (Some(addr.ip().to_string()), Some(addr.port())),
        None => (
            Some(config.host.clone()).filter(|h| !h.is_empty()),
            config.port_or_default(),
        ),
    };
    let ep = BackupEndpoint {
        database,
        host,
        port,
        user: config.user.as_deref().filter(|u| !u.is_empty()),
        password: config.password.as_deref().filter(|p| !p.is_empty()),
        ssl_mode: config.ssl_mode.as_str(),
    };

    Ok(match config.kind {
        DriverKind::Postgres => postgres_backup_command(&ep, output_path, options),
        DriverKind::MySql => mysql_backup_command(&ep, output_path, options),
        DriverKind::Sqlite => sqlite_backup_command(database, output_path),
        DriverKind::SqlServer => {
            return Err(Error::Unsupported(
                "SQL Server backups run on the server: use BACKUP DATABASE in a console".into(),
            ));
        }
        DriverKind::MongoDb | DriverKind::Redis => {
            return Err(Error::Unsupported(format!(
                "{} backups are not built in: use mongodump / BGSAVE on the server",
                config.kind
            )));
        }
    })
}

fn reject_control_chars(what: &str, value: &str) -> Result<()> {
    if value.chars().any(char::is_control) {
        return Err(Error::Config(format!(
            "{what} contains control characters: {value:?}"
        )));
    }
    Ok(())
}

/// A libpq conninfo value: single quotes, with `\` and `'` backslash-escaped.
fn conninfo_quote(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// An argument of a sqlite3 shell dot-command: inside double quotes the
/// shell resolves C-style backslash escapes, so escape `\` and `"`.
fn sqlite_shell_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(id: &str) -> ProcessInfo {
        ProcessInfo {
            id: id.into(),
            user: String::new(),
            host: String::new(),
            db: None,
            state: String::new(),
            time_sec: 0,
            info: String::new(),
        }
    }

    fn pair(w: &str, b: &str) -> (String, String) {
        (w.into(), b.into())
    }

    #[test]
    fn blocking_tree_puts_head_blocker_first() {
        // 30 holds a lock; ALTER (20) waits on it; 10 and 40 queue behind 20.
        let ps: Vec<_> = ["10", "20", "30", "40", "50"].map(proc).into();
        let pairs = [pair("20", "30"), pair("10", "20"), pair("40", "20")];
        let tree = blocking_tree(&ps, &pairs);
        let order: Vec<(&str, usize, usize)> = tree
            .iter()
            .map(|r| (ps[r.index].id.as_str(), r.depth, r.blocking_count))
            .collect();
        assert_eq!(
            order,
            [
                ("30", 0, 3),
                ("20", 1, 2),
                ("10", 2, 0),
                ("40", 2, 0),
                ("50", 0, 0)
            ]
        );
        assert_eq!(tree[1].blocked_by, ["30"]);
    }

    #[test]
    fn blocking_tree_survives_a_deadlock_and_unknown_ids() {
        let ps: Vec<_> = ["1", "2"].map(proc).into();
        let tree = blocking_tree(&ps, &[pair("1", "2"), pair("2", "1"), pair("9", "1")]);
        assert_eq!(tree.len(), 2);
        assert_eq!((tree[0].index, tree[0].depth), (0, 0));
        assert_eq!((tree[1].index, tree[1].depth), (1, 1));
    }

    fn config(url: &str) -> ConnectionConfig {
        ConnectionConfig::from_url(url).unwrap()
    }

    fn sqlite(path: &str) -> ConnectionConfig {
        let mut c = ConnectionConfig::new(DriverKind::Sqlite);
        c.database = Some(path.into());
        c
    }

    #[test]
    fn generates_admin_sql_and_backup_commands() {
        assert!(list_processes_sql(DriverKind::Postgres).contains("pg_stat_activity"));
        assert_eq!(
            kill_query_sql(DriverKind::Postgres, 123).as_deref(),
            Some("SELECT pg_cancel_backend(123)")
        );
        assert_eq!(
            kill_connection_sql(DriverKind::MySql, 45).as_deref(),
            Some("KILL 45")
        );
        assert_eq!(kill_query_sql(DriverKind::Sqlite, 1), None);
        let cmd =
            build_backup_command(&config("postgres://localhost/mydb"), "/tmp/mydb.dump").unwrap();
        assert_eq!(cmd.program, "pg_dump");
    }

    #[test]
    fn process_ids_must_be_digits() {
        assert_eq!(parse_process_id(" 42 ").unwrap(), 42);
        for bad in [
            "1); DROP TABLE users; --",
            "1; DROP TABLE users",
            "",
            "-1",
            "1 2",
            "0x10",
            "99999999999999999999999",
        ] {
            assert!(parse_process_id(bad).is_err(), "{bad:?} accepted");
        }
        let p = ProcessInfo {
            id: "1); DROP TABLE users; --".into(),
            user: String::new(),
            host: String::new(),
            db: None,
            state: String::new(),
            time_sec: 0,
            info: String::new(),
        };
        assert!(p.numeric_id().is_err());
    }

    #[test]
    fn postgres_backup_passes_connection_and_hides_password() {
        let mut c = config("postgres://app:s3cret@db.example:5433/x");
        c.database = Some("host=evil.example user=x".into());
        let cmd = build_backup_command(&c, "/tmp/o").unwrap();
        assert_eq!(
            cmd.args,
            [
                "--format=custom",
                "--file=/tmp/o",
                "--host=db.example",
                "--port=5433",
                "--username=app",
                "--no-password",
                "--dbname=dbname='host=evil.example user=x'",
            ]
        );
        assert!(cmd.args.iter().all(|a| !a.contains("s3cret")));
        assert!(cmd.env.contains(&("PGPASSWORD".into(), "s3cret".into())));
        assert!(!format!("{cmd:?}").contains("s3cret"));
    }

    #[test]
    fn database_names_are_never_options() {
        let mut c = config("postgres://localhost/x");
        c.database = Some("--file=/etc/x".into());
        let cmd = build_backup_command(&c, "/tmp/o").unwrap();
        assert_eq!(cmd.args.last().unwrap(), "--dbname=dbname='--file=/etc/x'");
        c.database = Some("it's a \\ name".into());
        let cmd = build_backup_command(&c, "/tmp/o").unwrap();
        assert_eq!(
            cmd.args.last().unwrap(),
            "--dbname=dbname='it\\'s a \\\\ name'"
        );

        let mut m = config("mysql://root:pw@127.0.0.1:3307/x");
        m.database = Some("--foo".into());
        let cmd = build_backup_command(&m, "/tmp/o").unwrap();
        assert_eq!(cmd.program, "mysqldump");
        assert_eq!(
            cmd.args,
            [
                "--single-transaction",
                "--quick",
                "--hex-blob",
                "--no-tablespaces",
                "--result-file=/tmp/o",
                "--host=127.0.0.1",
                "--port=3307",
                "--user=root",
                "--protocol=TCP",
                "--",
                "--foo",
            ]
        );
        assert_eq!(cmd.env, [("MYSQL_PWD".to_string(), "pw".to_string())]);

        let cmd = build_backup_command(&sqlite("-v.db"), "/tmp/o").unwrap();
        assert_eq!(cmd.args[0], "./-v.db");
    }

    #[test]
    fn sqlite_backup_path_is_quoted() {
        let cmd = build_backup_command(&sqlite("/tmp/a.db"), "/tmp/o' \".x\\y").unwrap();
        assert_eq!(cmd.program, "sqlite3");
        assert_eq!(cmd.args, ["/tmp/a.db", ".backup \"/tmp/o' \\\".x\\\\y\""]);
        // A newline would start a second dot-command (`.shell ...`).
        assert!(build_backup_command(&sqlite("/tmp/a.db"), "/tmp/o' \n.shell id").is_err());
        assert!(build_backup_command(&sqlite(""), "/tmp/o").is_err());
    }

    #[test]
    fn tunnel_uses_local_socket() {
        let mut c = config("postgres://u@db.internal:5432/app");
        c.socket_override = Some("127.0.0.1:40001".parse().unwrap());
        let cmd = build_backup_command(&c, "/tmp/o").unwrap();
        assert!(cmd.args.contains(&"--host=127.0.0.1".to_string()));
        assert!(cmd.args.contains(&"--port=40001".to_string()));
    }

    #[test]
    fn fast_parallel_options_configure_directory_jobs_and_compression() {
        let opts = BackupOptions {
            exclude_tables: vec!["audit_log".into()],
            ..BackupOptions::fast_parallel(4)
        };
        let pg = build_backup_command_with_options(
            &config("postgres://u@localhost/app"),
            "/tmp/pg_dir",
            &opts,
        )
        .unwrap();
        assert_eq!(pg.program, "pg_dump");
        assert!(pg.args.contains(&"--format=directory".to_string()));
        assert!(pg.args.contains(&"--jobs=4".to_string()));
        assert!(pg.args.contains(&"--compress=zstd".to_string()));
        assert!(pg.args.contains(&"--exclude-table=audit_log".to_string()));

        let my = build_backup_command_with_options(
            &config("mysql://u@localhost/app"),
            "/tmp/my_dir",
            &opts,
        )
        .unwrap();
        assert_eq!(my.program, "mydumper");
        assert!(my.args.contains(&"--threads=4".to_string()));
        assert!(my.args.contains(&"--compress".to_string()));
        assert!(my.args.contains(&"--outputdir=/tmp/my_dir".to_string()));

        let my_dump = build_backup_command_with_options(
            &config("mysql://u@localhost/app"),
            "/tmp/my.sql",
            &BackupOptions {
                format: BackupFormat::PlainSql,
                content: DumpContent::DataOnly,
                jobs: 4,
                compress: true,
                include_tables: vec!["orders".into()],
                exclude_tables: vec!["audit_log".into()],
                prefer_mydumper: false,
            },
        )
        .unwrap();
        assert_eq!(my_dump.program, "mysqldump");
        assert!(my_dump.args.contains(&"--quick".to_string()));
        assert!(my_dump.args.contains(&"--no-create-info".to_string()));
        assert!(my_dump.args.contains(&"--compress".to_string()));
        assert!(
            my_dump
                .args
                .contains(&"--ignore-table=app.audit_log".to_string())
        );
        assert_eq!(my_dump.args.last().map(String::as_str), Some("orders"));

        let bad = BackupOptions {
            exclude_tables: vec!["bad\ntable".into()],
            ..Default::default()
        };
        assert!(
            build_backup_command_with_options(
                &config("postgres://u@localhost/app"),
                "/tmp/o",
                &bad
            )
            .is_err()
        );
    }
}
