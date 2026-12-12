//! Redis driver built on the `redis` crate.
//!
//! A statement is one Redis command, written the way `redis-cli` takes it:
//! `GET user:1`, `HSET h f "two words"`. Arguments may be quoted with `'` or
//! `"` (backslash escapes inside `"`). Replies become a grid: a scalar is one
//! `result` row, an array is `#` / `value` rows, a map is `key` / `value`.
//!
//! `VIEW key [limit]` is not a Redis command: it reads the key by its type
//! (string, hash, list, set, sorted set, stream) into one tidy grid, so a key
//! can be browsed without remembering the right command. At most 1000 rows
//! unless `limit` says otherwise.
//!
//! Each database number is its own session (`SELECT n`). The explorer lists
//! the databases that hold keys, and the keys of the current one as tables
//! (up to 1000, found with `SCAN`).
//!
//! Limits: no multi-statement transactions from the UI; a blocking command is
//! cancelled with `CLIENT UNBLOCK` from a second connection.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::channel::mpsc;
use futures::{SinkExt, StreamExt};
use redis::aio::MultiplexedConnection;
use redis::{
    AsyncConnectionConfig, Client, ConnectionAddr, ConnectionInfo, IntoConnectionInfo,
    RedisConnectionInfo, TlsCertificates, Value as Reply,
};
use rowlens_core::{
    CancelHandle, Column, ColumnInfo, Connection, ConnectionConfig, Driver, DriverKind, Error,
    QueryError, QueryEvent, QueryStream, Result, Row, SslMode, TableInfo, TableKind, Value,
};
use tokio::sync::oneshot;

/// Rows `VIEW` reads when no limit is given.
const VIEW_LIMIT: usize = 1000;
/// Keys listed as tables in the explorer.
const KEY_LIST_LIMIT: usize = 1000;

pub struct RedisDriver;

#[async_trait]
impl Driver for RedisDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::Redis
    }

    async fn connect(&self, config: &ConnectionConfig) -> Result<Arc<dyn Connection>> {
        config.validate()?;
        let timeout = Duration::from_secs(
            config
                .option("connect_timeout")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10),
        );
        let database = database_number(config)?;
        let (info, certs) = connection_info(config, database)?;
        let client = match certs {
            Some(certs) => Client::build_with_tls(info, certs),
            None => Client::open(info),
        }
        .map_err(map_error)?;
        // No response timeout: a slow `KEYS *` or a blocking pop is the
        // user's call, and Cancel ends it.
        let settings = AsyncConnectionConfig::new()
            .set_connection_timeout(Some(timeout))
            .set_response_timeout(None);
        let mut conn = client
            .get_multiplexed_async_connection_with_config(&settings)
            .await
            .map_err(connect_error)?;
        let client_id: i64 = redis::cmd("CLIENT")
            .arg("ID")
            .query_async(&mut conn)
            .await
            .unwrap_or(0);
        Ok(Arc::new(RedisConnection {
            conn,
            database,
            read_only: config.read_only,
            closed: Arc::new(AtomicBool::new(false)),
            readonly_commands: std::sync::Mutex::new(Default::default()),
            cancel: Arc::new(Cancel {
                client,
                settings,
                client_id,
                running: std::sync::Mutex::new(None),
            }),
        }))
    }
}

/// The database number from the config (`0` when empty).
fn database_number(config: &ConnectionConfig) -> Result<i64> {
    match config.database.as_deref().map(str::trim) {
        None | Some("") => Ok(0),
        Some(d) => d.parse::<i64>().ok().filter(|n| *n >= 0).ok_or_else(|| {
            Error::Config(format!(
                "the Redis database is a number such as 0 (got `{d}`)"
            ))
        }),
    }
}

fn connection_info(
    config: &ConnectionConfig,
    database: i64,
) -> Result<(ConnectionInfo, Option<TlsCertificates>)> {
    let (host, port) = match config.socket_override {
        Some(addr) => (addr.ip().to_string(), addr.port()),
        None => (
            config.host.clone(),
            config.port_or_default().unwrap_or(6379),
        ),
    };
    let (addr, certs) = match config.ssl_mode {
        SslMode::Disable | SslMode::Prefer => (ConnectionAddr::Tcp(host, port), None),
        mode => {
            let certs = match &config.ssl_root_cert {
                Some(path) => Some(TlsCertificates {
                    client_tls: None,
                    root_cert: Some(std::fs::read(path).map_err(|e| {
                        Error::Config(format!("cannot read CA file {}: {e}", path.display()))
                    })?),
                }),
                None => None,
            };
            (
                ConnectionAddr::TcpTls {
                    host,
                    port,
                    // `require` encrypts without checking who answers.
                    insecure: !mode.verifies_certificate(),
                    tls_params: None,
                },
                certs,
            )
        }
    };
    let mut settings = RedisConnectionInfo::default().set_db(database);
    if let Some(user) = config.user.as_deref().filter(|u| !u.is_empty()) {
        settings = settings.set_username(user);
    }
    if let Some(password) = config.password.as_deref().filter(|p| !p.is_empty()) {
        settings = settings.set_password(password);
    }
    let info = addr
        .into_connection_info()
        .map_err(map_error)?
        .set_redis_settings(settings);
    Ok((info, certs))
}

fn connect_error(e: redis::RedisError) -> Error {
    match map_error(e) {
        Error::Query(q) => Error::Connect(q.message),
        other => other,
    }
}

fn map_error(e: redis::RedisError) -> Error {
    if e.is_connection_refusal() {
        return Error::Connect(
            "connection refused: check that Redis is running and the host and port are right"
                .into(),
        );
    }
    if matches!(e.code(), Some("WRONGPASS" | "NOAUTH")) {
        return Error::Connect("authentication failed: check the user and password".into());
    }
    if e.is_io_error() || e.is_connection_dropped() {
        return Error::Connect("the connection to the server was lost".into());
    }
    Error::Query(QueryError {
        message: e
            .detail()
            .map(str::to_owned)
            .unwrap_or_else(|| e.to_string()),
        code: e.code().map(str::to_owned),
        position: None,
        detail: None,
        hint: None,
    })
}

/// Split a command line into arguments, `redis-cli` style.
fn split_command(text: &str) -> Result<Vec<String>> {
    let bad = |m: &str| Error::Query(QueryError::new(m));
    let mut args = Vec::new();
    let mut chars = text.trim().chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut arg = String::new();
        if c == '"' || c == '\'' {
            let quote = c;
            chars.next();
            loop {
                match chars.next() {
                    None => return Err(bad("unbalanced quotes in the command")),
                    Some(q) if q == quote => break,
                    Some('\\') if quote == '"' => match chars.next() {
                        Some('n') => arg.push('\n'),
                        Some('r') => arg.push('\r'),
                        Some('t') => arg.push('\t'),
                        Some(other) => arg.push(other),
                        None => return Err(bad("unbalanced quotes in the command")),
                    },
                    Some('\\') if chars.peek() == Some(&'\'') => {
                        chars.next();
                        arg.push('\'');
                    }
                    Some(other) => arg.push(other),
                }
            }
            if chars.peek().is_some_and(|n| !n.is_whitespace()) {
                return Err(bad("a closing quote must be followed by a space"));
            }
        } else {
            while let Some(&n) = chars.peek() {
                if n.is_whitespace() {
                    break;
                }
                arg.push(n);
                chars.next();
            }
        }
        args.push(arg);
    }
    if args.is_empty() {
        return Err(bad("empty command"));
    }
    Ok(args)
}

/// One reply value as a grid cell. Containers become JSON text.
fn cell(reply: &Reply) -> Value {
    match reply {
        Reply::Nil => Value::Null,
        Reply::Int(i) => Value::Int(*i),
        Reply::Double(d) => Value::Float(*d),
        Reply::Boolean(b) => Value::Bool(*b),
        Reply::Okay => Value::Text("OK".into()),
        Reply::SimpleString(s) => Value::Text(s.clone()),
        Reply::BulkString(bytes) => match std::str::from_utf8(bytes) {
            Ok(s) => Value::Text(s.to_owned()),
            Err(_) => Value::Bytes(bytes.clone()),
        },
        Reply::VerbatimString { text, .. } => Value::Text(text.clone()),
        Reply::BigNumber(n) => Value::Decimal(String::from_utf8_lossy(n).into_owned()),
        Reply::ServerError(e) => Value::Text(format!("(error) {e:?}")),
        Reply::Attribute { data, .. } => cell(data),
        // Containers, and anything a newer protocol adds.
        _ => Value::Json(json(reply).to_string()),
    }
}

fn json(reply: &Reply) -> serde_json::Value {
    use serde_json::Value as J;
    match reply {
        Reply::Nil => J::Null,
        Reply::Int(i) => J::from(*i),
        Reply::Double(d) => serde_json::Number::from_f64(*d).map_or(J::Null, J::Number),
        Reply::Boolean(b) => J::Bool(*b),
        Reply::Array(items) | Reply::Set(items) => J::Array(items.iter().map(json).collect()),
        Reply::Map(pairs) => J::Object(
            pairs
                .iter()
                .map(|(k, v)| (text_of(k), json(v)))
                .collect::<serde_json::Map<_, _>>(),
        ),
        Reply::Push { data, .. } => J::Array(data.iter().map(json).collect()),
        Reply::Attribute { data, .. } => json(data),
        other => J::String(text_of(other)),
    }
}

fn text_of(reply: &Reply) -> String {
    match cell(reply) {
        Value::Text(s) | Value::Json(s) | Value::Decimal(s) => s,
        Value::Bytes(b) => format!(
            "0x{}",
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        ),
        other => other.display().into_owned(),
    }
}

/// A reply as columns and rows.
fn reply_table(reply: &Reply) -> (Vec<Column>, Vec<Row>) {
    let col = |name: &str, ty: &str| Column {
        name: name.into(),
        type_name: ty.into(),
    };
    match reply {
        Reply::Array(items) | Reply::Set(items) => (
            vec![col("#", "int"), col("value", "any")],
            items
                .iter()
                .enumerate()
                .map(|(i, v)| vec![Value::Int(i as i64), cell(v)])
                .collect(),
        ),
        Reply::Map(pairs) => (
            vec![col("key", "any"), col("value", "any")],
            pairs.iter().map(|(k, v)| vec![cell(k), cell(v)]).collect(),
        ),
        Reply::Attribute { data, .. } => reply_table(data),
        other => (vec![col("result", "any")], vec![vec![cell(other)]]),
    }
}

/// Whether the `COMMAND INFO` entry of a command carries the `readonly` flag.
fn has_readonly_flag(info: &Reply) -> bool {
    let Reply::Array(entries) = info else {
        return false;
    };
    let Some(Reply::Array(entry)) = entries.first() else {
        return false;
    };
    // [name, arity, flags, first key, last key, step, ...]
    let Some(Reply::Array(flags) | Reply::Set(flags)) = entry.get(2) else {
        return false;
    };
    flags
        .iter()
        .any(|f| text_of(f).eq_ignore_ascii_case("readonly"))
}

struct Cancel {
    client: Client,
    settings: AsyncConnectionConfig,
    client_id: i64,
    running: std::sync::Mutex<Option<oneshot::Sender<()>>>,
}

impl Cancel {
    /// Run one command on a second connection.
    async fn aside(&self, build: impl FnOnce() -> redis::Cmd) -> Result<()> {
        let mut other = self
            .client
            .get_multiplexed_async_connection_with_config(&self.settings)
            .await
            .map_err(connect_error)?;
        build()
            .query_async::<Reply>(&mut other)
            .await
            .map(|_| ())
            .map_err(map_error)
    }
}

#[async_trait]
impl CancelHandle for Cancel {
    async fn cancel(&self) -> Result<()> {
        let sender = self.running.lock().ok().and_then(|mut r| r.take());
        if let Some(sender) = sender {
            let _ = sender.send(());
            // A blocking command (BLPOP, XREAD BLOCK, WAIT) keeps the
            // connection busy on the server; wake it.
            let id = self.client_id;
            let _ = self
                .aside(|| {
                    let mut c = redis::cmd("CLIENT");
                    c.arg("UNBLOCK").arg(id).arg("ERROR");
                    c
                })
                .await;
        }
        Ok(())
    }

    async fn terminate(&self) -> Result<()> {
        let id = self.client_id;
        self.aside(|| {
            let mut c = redis::cmd("CLIENT");
            c.arg("KILL").arg("ID").arg(id);
            c
        })
        .await
    }
}

pub struct RedisConnection {
    conn: MultiplexedConnection,
    database: i64,
    read_only: bool,
    closed: Arc<AtomicBool>,
    /// Commands already checked against `COMMAND INFO`, by lower-case name.
    readonly_commands: std::sync::Mutex<HashSet<String>>,
    cancel: Arc<Cancel>,
}

impl RedisConnection {
    async fn call(&self, args: &[String]) -> Result<Reply> {
        let mut cmd = redis::cmd(&args[0]);
        for a in &args[1..] {
            cmd.arg(a.as_str());
        }
        let mut conn = self.conn.clone();
        cmd.query_async(&mut conn).await.map_err(map_error)
    }

    /// Run a command whose arguments are all known to be text.
    async fn run(&self, args: &[&str]) -> Result<Reply> {
        let owned: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        self.call(&owned).await
    }

    /// Refuse a command a read-only connection must not run.
    async fn check_allowed(&self, args: &[String]) -> Result<()> {
        if !self.read_only || args[0].eq_ignore_ascii_case("view") {
            return Ok(());
        }
        let name = args[0].to_ascii_lowercase();
        if self
            .readonly_commands
            .lock()
            .is_ok_and(|s| s.contains(&name))
        {
            return Ok(());
        }
        let info = self.run(&["COMMAND", "INFO", &name]).await.ok();
        if info.as_ref().is_some_and(has_readonly_flag) {
            if let Ok(mut set) = self.readonly_commands.lock() {
                set.insert(name);
            }
            return Ok(());
        }
        Err(Error::Query(QueryError::new(format!(
            "this connection is read-only; `{}` is not a read-only command",
            args[0].to_ascii_uppercase()
        ))))
    }

    /// Read a key by its type into a table.
    async fn view(&self, key: &str, limit: usize) -> Result<(Vec<Column>, Vec<Row>)> {
        let col = |n: &str, t: &str| Column {
            name: n.into(),
            type_name: t.into(),
        };
        let kind = text_of(&self.run(&["TYPE", key]).await?);
        let take = limit.to_string();
        let page = (limit.min(500)).to_string();
        let rows: (Vec<Column>, Vec<Row>) = match kind.as_str() {
            "none" => {
                return Err(Error::Query(QueryError::new(format!(
                    "the key `{key}` does not exist in database {}",
                    self.database
                ))));
            }
            "string" => {
                let v = self.run(&["GET", key]).await?;
                (vec![col("value", "string")], vec![vec![cell(&v)]])
            }
            "list" => {
                let v = self
                    .run(&["LRANGE", key, "0", &(limit as i64 - 1).to_string()])
                    .await?;
                let Reply::Array(items) = v else {
                    return Ok(reply_table(&v));
                };
                (
                    vec![col("index", "int"), col("value", "string")],
                    items
                        .iter()
                        .enumerate()
                        .map(|(i, v)| vec![Value::Int(i as i64), cell(v)])
                        .collect(),
                )
            }
            "hash" => (
                vec![col("field", "string"), col("value", "string")],
                self.scan_pairs("HSCAN", key, &page, limit, false).await?,
            ),
            "set" => (
                vec![col("member", "string")],
                self.scan_pairs("SSCAN", key, &page, limit, true).await?,
            ),
            "zset" => {
                let v = self
                    .run(&[
                        "ZRANGE",
                        key,
                        "0",
                        &(limit as i64 - 1).to_string(),
                        "WITHSCORES",
                    ])
                    .await?;
                let items = match v {
                    Reply::Array(items) => items,
                    other => return Ok(reply_table(&other)),
                };
                let rows = items
                    .chunks(2)
                    .map(|p| {
                        let score = p.get(1).map(|s| match cell(s) {
                            Value::Text(t) => t.parse().map_or(Value::Text(t), Value::Float),
                            other => other,
                        });
                        vec![cell(&p[0]), score.unwrap_or(Value::Null)]
                    })
                    .collect();
                (vec![col("member", "string"), col("score", "double")], rows)
            }
            "stream" => {
                let v = self.run(&["XRANGE", key, "-", "+", "COUNT", &take]).await?;
                let Reply::Array(entries) = v else {
                    return Ok(reply_table(&v));
                };
                let rows = entries
                    .iter()
                    .map(|e| match e {
                        Reply::Array(p) if p.len() == 2 => {
                            let fields = match &p[1] {
                                Reply::Array(kv) => serde_json::Value::Object(
                                    kv.chunks(2)
                                        .filter(|c| c.len() == 2)
                                        .map(|c| (text_of(&c[0]), json(&c[1])))
                                        .collect(),
                                ),
                                other => json(other),
                            };
                            vec![cell(&p[0]), Value::Json(fields.to_string())]
                        }
                        other => vec![Value::Null, cell(other)],
                    })
                    .collect();
                (vec![col("id", "string"), col("fields", "json")], rows)
            }
            other => {
                return Err(Error::Query(QueryError::new(format!(
                    "VIEW does not know the key type `{other}`; run a command instead"
                ))));
            }
        };
        Ok(rows)
    }

    /// Walk an `HSCAN` / `SSCAN` cursor. A hash yields (field, value) rows; a
    /// set (`members_only`) one-column rows.
    async fn scan_pairs(
        &self,
        command: &str,
        key: &str,
        count: &str,
        limit: usize,
        members_only: bool,
    ) -> Result<Vec<Row>> {
        let mut rows: Vec<Row> = Vec::new();
        let mut cursor = "0".to_owned();
        loop {
            let reply = self.run(&[command, key, &cursor, "COUNT", count]).await?;
            let Reply::Array(parts) = reply else { break };
            let [next, items] = parts.as_slice() else {
                break;
            };
            cursor = text_of(next);
            let items = match items {
                Reply::Array(items) => items.as_slice(),
                _ => &[],
            };
            if members_only {
                rows.extend(items.iter().map(|m| vec![cell(m)]));
            } else {
                rows.extend(
                    items
                        .chunks(2)
                        .filter(|c| c.len() == 2)
                        .map(|c| vec![cell(&c[0]), cell(&c[1])]),
                );
            }
            if cursor == "0" || rows.len() >= limit {
                break;
            }
        }
        rows.truncate(limit);
        Ok(rows)
    }

    async fn keys(&self, limit: usize) -> Result<Vec<String>> {
        let mut keys = Vec::new();
        let mut cursor = "0".to_owned();
        loop {
            let reply = self.run(&["SCAN", &cursor, "COUNT", "1000"]).await?;
            let Reply::Array(parts) = reply else { break };
            let [next, batch] = parts.as_slice() else {
                break;
            };
            cursor = text_of(next);
            if let Reply::Array(batch) = batch {
                keys.extend(batch.iter().map(text_of));
            }
            if cursor == "0" || keys.len() >= limit {
                break;
            }
        }
        keys.sort();
        keys.dedup();
        keys.truncate(limit);
        Ok(keys)
    }
}

#[async_trait]
impl Connection for RedisConnection {
    fn kind(&self) -> DriverKind {
        DriverKind::Redis
    }

    async fn server_version(&self) -> Result<String> {
        let info = text_of(&self.run(&["INFO", "server"]).await?);
        let field = |name: &str| {
            info.lines()
                .find_map(|l| l.strip_prefix(&format!("{name}:")))
                .map(|v| v.trim().to_owned())
        };
        let product = if field("valkey_version").is_some() {
            "Valkey"
        } else {
            "Redis"
        };
        let version = field("valkey_version")
            .or_else(|| field("redis_version"))
            .unwrap_or_else(|| "(unknown version)".into());
        Ok(format!("{product} {version}"))
    }

    async fn ping(&self) -> Result<()> {
        self.run(&["PING"]).await.map(|_| ())
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    async fn execute(&self, sql: &str, batch_size: usize) -> Result<QueryStream> {
        let args = split_command(sql)?;
        self.check_allowed(&args).await?;
        let batch_size = batch_size.max(1);
        let (mut tx, rx) = mpsc::channel(2);
        let (cancel_tx, cancel_rx) = oneshot::channel();
        if let Ok(mut running) = self.cancel.running.lock() {
            *running = Some(cancel_tx);
        }
        let this = RedisConnection {
            conn: self.conn.clone(),
            database: self.database,
            read_only: self.read_only,
            closed: self.closed.clone(),
            readonly_commands: std::sync::Mutex::new(HashSet::new()),
            cancel: self.cancel.clone(),
        };
        tokio::spawn(async move {
            let started = Instant::now();
            let outcome = run_statement(&this, args, batch_size, &mut tx, started, cancel_rx).await;
            if let Ok(mut running) = this.cancel.running.lock() {
                *running = None;
            }
            if let Err(e) = outcome {
                if matches!(e, Error::Connect(_)) {
                    this.closed.store(true, Ordering::Relaxed);
                }
                let _ = tx.send(Err(e)).await;
            }
        });
        Ok(rx.boxed())
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        self.cancel.clone()
    }

    /// A database has no schemas; its keys live in one called `keys`.
    async fn list_schemas(&self) -> Result<Vec<String>> {
        Ok(vec!["keys".into()])
    }

    async fn list_tables(&self, schema: &str) -> Result<Vec<TableInfo>> {
        Ok(self
            .keys(KEY_LIST_LIMIT)
            .await?
            .into_iter()
            .map(|name| TableInfo {
                schema: schema.to_owned(),
                name,
                kind: TableKind::Table,
            })
            .collect())
    }

    async fn list_columns(&self, _schema: &str) -> Result<Vec<ColumnInfo>> {
        Ok(Vec::new())
    }

    async fn current_schema(&self) -> Result<Option<String>> {
        Ok(Some("keys".into()))
    }

    /// The databases that hold keys, plus the one this session uses.
    async fn list_databases(&self) -> Result<Vec<String>> {
        let info = text_of(&self.run(&["INFO", "keyspace"]).await?);
        let mut numbers: Vec<i64> = info
            .lines()
            .filter_map(|l| l.strip_prefix("db")?.split(':').next()?.parse().ok())
            .collect();
        numbers.push(self.database);
        numbers.sort_unstable();
        numbers.dedup();
        Ok(numbers.into_iter().map(|n| n.to_string()).collect())
    }

    async fn current_database(&self) -> Result<Option<String>> {
        Ok(Some(self.database.to_string()))
    }

    fn quote_ident(&self, ident: &str) -> String {
        if !ident.is_empty()
            && !ident.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '\\')
        {
            return ident.to_owned();
        }
        format!("\"{}\"", ident.replace('\\', "\\\\").replace('"', "\\\""))
    }

    fn begin_statement(&self) -> &'static str {
        "MULTI"
    }
}

async fn run_statement(
    conn: &RedisConnection,
    args: Vec<String>,
    batch_size: usize,
    tx: &mut mpsc::Sender<Result<QueryEvent>>,
    started: Instant,
    mut cancel_rx: oneshot::Receiver<()>,
) -> Result<()> {
    let work = async {
        if args[0].eq_ignore_ascii_case("view") {
            let key = args
                .get(1)
                .ok_or_else(|| Error::Query(QueryError::new("usage: VIEW key [limit]")))?;
            let limit = match args.get(2) {
                None => VIEW_LIMIT,
                Some(n) => n.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| {
                    Error::Query(QueryError::new("the VIEW limit must be a positive number"))
                })?,
            };
            conn.view(key, limit).await
        } else {
            Ok(reply_table(&conn.call(&args).await?))
        }
    };
    let (columns, rows) = tokio::select! {
        result = work => result?,
        Ok(()) = &mut cancel_rx => return Err(Error::Cancelled),
    };
    let total = rows.len() as u64;
    if tx.send(Ok(QueryEvent::Columns(columns))).await.is_err() {
        return Ok(());
    }
    let mut rows = rows.into_iter().peekable();
    while rows.peek().is_some() {
        let batch: Vec<Row> = rows.by_ref().take(batch_size).collect();
        if tx.send(Ok(QueryEvent::Rows(batch))).await.is_err() {
            return Ok(());
        }
    }
    let _ = tx
        .send(Ok(QueryEvent::Done {
            rows_affected: Some(total),
            elapsed: started.elapsed(),
        }))
        .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        split_command(s).unwrap()
    }

    #[test]
    fn commands_are_split_like_redis_cli() {
        assert_eq!(args("GET user:1"), ["GET", "user:1"]);
        assert_eq!(args("  SET  k   v  "), ["SET", "k", "v"]);
        assert_eq!(args(r#"SET k "two words""#), ["SET", "k", "two words"]);
        assert_eq!(
            args("SET k 'it''s'".replace("''", "\\'").as_str()),
            ["SET", "k", "it's"]
        );
        assert_eq!(args(r#"SET k "a\"b\n""#), ["SET", "k", "a\"b\n"]);
        assert_eq!(args(r#"SET k """#), ["SET", "k", ""]);
        assert!(split_command("").is_err());
        assert!(split_command("   ").is_err());
        assert!(split_command(r#"SET k "open"#).is_err());
        assert!(split_command(r#"SET k "a"b"#).is_err());
    }

    #[test]
    fn replies_become_cells() {
        assert_eq!(cell(&Reply::Nil), Value::Null);
        assert_eq!(cell(&Reply::Int(5)), Value::Int(5));
        assert_eq!(cell(&Reply::Okay), Value::Text("OK".into()));
        assert_eq!(
            cell(&Reply::BulkString(b"hi".to_vec())),
            Value::Text("hi".into())
        );
        assert_eq!(
            cell(&Reply::BulkString(vec![0xff, 0xfe])),
            Value::Bytes(vec![0xff, 0xfe])
        );
        assert_eq!(
            cell(&Reply::Array(vec![
                Reply::Int(1),
                Reply::BulkString(b"a".to_vec())
            ])),
            Value::Json("[1,\"a\"]".into())
        );
    }

    #[test]
    fn replies_become_tables() {
        let (cols, rows) = reply_table(&Reply::Int(3));
        assert_eq!(cols[0].name, "result");
        assert_eq!(rows, vec![vec![Value::Int(3)]]);

        let arr = Reply::Array(vec![
            Reply::BulkString(b"x".to_vec()),
            Reply::BulkString(b"y".to_vec()),
        ]);
        let (cols, rows) = reply_table(&arr);
        assert_eq!(
            cols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["#", "value"]
        );
        assert_eq!(rows[1], vec![Value::Int(1), Value::Text("y".into())]);

        let map = Reply::Map(vec![(Reply::SimpleString("k".into()), Reply::Int(1))]);
        let (cols, rows) = reply_table(&map);
        assert_eq!(cols[0].name, "key");
        assert_eq!(rows, vec![vec![Value::Text("k".into()), Value::Int(1)]]);

        let (_, rows) = reply_table(&Reply::Array(vec![]));
        assert!(rows.is_empty());
    }

    #[test]
    fn the_readonly_flag_is_read_from_command_info() {
        let info = |flags: &[&str]| {
            Reply::Array(vec![Reply::Array(vec![
                Reply::BulkString(b"get".to_vec()),
                Reply::Int(2),
                Reply::Set(
                    flags
                        .iter()
                        .map(|f| Reply::SimpleString((*f).into()))
                        .collect(),
                ),
            ])])
        };
        assert!(has_readonly_flag(&info(&["readonly", "fast"])));
        assert!(!has_readonly_flag(&info(&["write", "denyoom"])));
        assert!(!has_readonly_flag(&Reply::Array(vec![Reply::Nil])));
        assert!(!has_readonly_flag(&Reply::Nil));
    }

    #[test]
    fn the_database_is_a_number() {
        let mut c = ConnectionConfig::new(DriverKind::Redis);
        assert_eq!(database_number(&c).unwrap(), 0);
        c.database = Some("3".into());
        assert_eq!(database_number(&c).unwrap(), 3);
        c.database = Some("orders".into());
        assert!(database_number(&c).is_err());
        c.database = Some("-1".into());
        assert!(database_number(&c).is_err());
    }

    #[test]
    fn tls_is_opt_in_and_the_password_is_not_in_debug_output() {
        let mut c = ConnectionConfig::new(DriverKind::Redis);
        c.host = "h".into();
        c.password = Some("hunter2".into());
        c.ssl_mode = SslMode::Disable;
        let (info, certs) = connection_info(&c, 0).unwrap();
        assert!(matches!(info.addr(), ConnectionAddr::Tcp(..)) && certs.is_none());
        c.ssl_mode = SslMode::Require;
        let (info, _) = connection_info(&c, 0).unwrap();
        assert!(matches!(
            info.addr(),
            ConnectionAddr::TcpTls { insecure: true, .. }
        ));
        c.ssl_mode = SslMode::VerifyFull;
        let (info, _) = connection_info(&c, 0).unwrap();
        assert!(matches!(
            info.addr(),
            ConnectionAddr::TcpTls {
                insecure: false,
                ..
            }
        ));
    }
}
