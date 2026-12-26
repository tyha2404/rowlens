//! SQL Server / Azure SQL driver built on `tiberius` (TDS over rustls).
//!
//! * Queries without parameters run as plain batches; with parameters they go
//!   through `sp_executesql` and use `@P1`, `@P2`, … placeholders.
//! * Cancelling sends a TDS attention signal, so the session survives.
//!   `terminate` kills the session (`KILL <spid>`) from a second connection.
//! * Only SQL logins are supported (no Windows / integrated authentication).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use futures::channel::mpsc;
use futures::{SinkExt, StreamExt, TryStreamExt};
use rowlens_core::{
    CancelHandle, Column, ColumnInfo, Connection, ConnectionConfig, Driver, DriverKind, Error,
    ForeignKeyInfo, QueryError, QueryEvent, QueryStream, Result, Row, SslMode, TableInfo,
    TableKind, Value,
};
use tiberius::numeric::Numeric;
use tiberius::{AuthMethod, ColumnData, EncryptionLevel, FromSql, QueryItem};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, oneshot};
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

type Client = tiberius::Client<Compat<TcpStream>>;

const FLUSH_INTERVAL: Duration = Duration::from_millis(50);
const DEFAULT_PORT: u16 = 1433;
const SYSTEM_SCHEMAS: [&str; 2] = ["sys", "information_schema"];
const SYSTEM_DATABASES: [&str; 4] = ["master", "model", "msdb", "tempdb"];

pub struct SqlServerDriver;

#[async_trait]
impl Driver for SqlServerDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::SqlServer
    }

    async fn connect(&self, config: &ConnectionConfig) -> Result<Arc<dyn Connection>> {
        config.validate()?;
        if config.user.as_deref().is_none_or(|u| u.trim().is_empty()) {
            return Err(Error::Config(
                "SQL Server needs a user name and password (Windows authentication is not supported)"
                    .into(),
            ));
        }
        // tiberius uses a process-wide default provider when one is installed,
        // and otherwise falls back to aws-lc-rs. Keep every connection on ring.
        crate::install_crypto_provider();

        let timeout = Duration::from_secs(
            config
                .option("connect_timeout")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10),
        );
        let tds = tds_config(config);
        let mut client = open(&tds, timeout).await?;

        let spid: i16 = match client.simple_query("SELECT CAST(@@SPID AS smallint)").await {
            Ok(stream) => {
                let rows = stream.into_first_result().await.map_err(map_error)?;
                rows.first().and_then(|r| r.get::<i16, _>(0)).unwrap_or(0)
            }
            Err(e) => return Err(map_error(e)),
        };
        if let Some(s) = config.session_timeouts().lock_secs {
            let sql = format!("SET LOCK_TIMEOUT {}", u64::from(s) * 1000);
            if let Err(e) = client.simple_query(sql).await {
                tracing::debug!("SET LOCK_TIMEOUT: {e}");
            }
        }
        Ok(Arc::new(SqlServerConnection {
            client: Arc::new(Mutex::new(client)),
            cancel: Arc::new(Cancel {
                tds,
                spid,
                timeout,
                running: std::sync::Mutex::new(None),
            }),
            closed: Arc::new(AtomicBool::new(false)),
            read_only: config.read_only,
        }))
    }
}

/// How `ssl_mode` maps onto TDS: encryption level, and whether the server
/// certificate is checked at all. `Prefer` encrypts when the server can;
/// `Require` encrypts without checking the certificate (self-signed servers);
/// the verify modes check it (tiberius cannot skip only the host name, so
/// `VerifyCa` is as strict as `VerifyFull`).
fn tls_policy(mode: SslMode) -> (EncryptionLevel, bool) {
    match mode {
        SslMode::Disable => (EncryptionLevel::NotSupported, false),
        SslMode::Prefer => (EncryptionLevel::On, true),
        SslMode::Require => (EncryptionLevel::Required, true),
        SslMode::VerifyCa | SslMode::VerifyFull => (EncryptionLevel::Required, false),
    }
}

fn tds_config(config: &ConnectionConfig) -> tiberius::Config {
    let mut tds = tiberius::Config::new();
    match config.socket_override {
        Some(addr) => {
            tds.host(addr.ip().to_string());
            tds.port(addr.port());
            // Through a tunnel the socket is local; the certificate names `host`.
            tds.hostname_in_certificate(config.host.clone());
        }
        None => {
            tds.host(config.host.clone());
            tds.port(config.port_or_default().unwrap_or(DEFAULT_PORT));
        }
    }
    if let Some(db) = config.database.as_deref().filter(|d| !d.is_empty()) {
        tds.database(db);
    }
    tds.authentication(AuthMethod::sql_server(
        config.user.clone().unwrap_or_default(),
        config.password.clone().unwrap_or_default(),
    ));
    tds.application_name("Rowlens");
    let (level, trust) = tls_policy(config.ssl_mode);
    tds.encryption(level);
    if trust {
        tds.trust_cert();
    } else if let Some(ca) = &config.ssl_root_cert {
        tds.trust_cert_ca(ca.display().to_string());
    }
    // A hint for availability-group routing only: `execute_with_params` is what
    // refuses writes, because T-SQL has no read-only session.
    tds.readonly(config.read_only);
    tds
}

async fn open(tds: &tiberius::Config, timeout: Duration) -> Result<Client> {
    let connect = async {
        let tcp = TcpStream::connect(tds.get_addr())
            .await
            .map_err(|e| Error::Connect(e.to_string()))?;
        tcp.set_nodelay(true).ok();
        Client::connect(tds.clone(), tcp.compat_write())
            .await
            .map_err(connect_error)
    };
    match tokio::time::timeout(timeout, connect).await {
        Ok(result) => result,
        Err(_) => Err(Error::Connect("connection timed out".into())),
    }
}

fn connect_error(e: tiberius::error::Error) -> Error {
    Error::Connect(match &e {
        tiberius::error::Error::Server(s) => s.message().to_owned(),
        other => other.to_string(),
    })
}

fn map_error(e: tiberius::error::Error) -> Error {
    use tiberius::error::Error as E;
    match e {
        E::Server(s) => Error::Query(QueryError {
            message: s.message().to_owned(),
            code: Some(s.code().to_string()),
            position: None,
            detail: (!s.procedure().is_empty())
                .then(|| format!("in {} at line {}", s.procedure(), s.line())),
            hint: None,
        }),
        E::Io { .. } | E::Tls(_) | E::Routing { .. } => {
            Error::Connect(format!("connection lost: {e}"))
        }
        other => Error::Query(QueryError::new(other.to_string())),
    }
}

/// Wakes the task streaming the running statement, and kills the session.
struct Cancel {
    tds: tiberius::Config,
    spid: i16,
    timeout: Duration,
    running: std::sync::Mutex<Option<oneshot::Sender<()>>>,
}

#[async_trait]
impl CancelHandle for Cancel {
    async fn cancel(&self) -> Result<()> {
        let sender = self.running.lock().ok().and_then(|mut r| r.take());
        if let Some(sender) = sender {
            // The streaming task sends the attention signal; the session lives on.
            let _ = sender.send(());
        }
        Ok(())
    }

    async fn terminate(&self) -> Result<()> {
        let mut other = open(&self.tds, self.timeout).await?;
        other
            .simple_query(format!("KILL {}", self.spid))
            .await
            .map_err(map_error)?
            .into_results()
            .await
            .map_err(map_error)?;
        Ok(())
    }
}

pub struct SqlServerConnection {
    client: Arc<Mutex<Client>>,
    cancel: Arc<Cancel>,
    closed: Arc<AtomicBool>,
    /// T-SQL has no read-only session: writes are refused before sending.
    read_only: bool,
}

impl SqlServerConnection {
    /// Run a catalog query with text parameters and return its rows.
    async fn rows(&self, sql: &str, params: &[&str]) -> Result<Vec<tiberius::Row>> {
        let mut client = self.client.lock().await;
        let mut query = tiberius::Query::new(sql);
        for p in params {
            query.bind(*p);
        }
        let stream = query.query(&mut client).await.map_err(map_error)?;
        stream.into_first_result().await.map_err(map_error)
    }
}

fn text(row: &tiberius::Row, i: usize) -> String {
    row.get::<&str, _>(i).unwrap_or_default().to_owned()
}

#[async_trait]
impl Connection for SqlServerConnection {
    fn kind(&self) -> DriverKind {
        DriverKind::SqlServer
    }

    async fn server_version(&self) -> Result<String> {
        let rows = self
            .rows(
                "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(50)), \
                 CAST(SERVERPROPERTY('Edition') AS nvarchar(100)), \
                 CAST(SERVERPROPERTY('EngineEdition') AS int)",
                &[],
            )
            .await?;
        let row = rows.first();
        Ok(version_label(
            &row.map(|r| text(r, 0)).unwrap_or_default(),
            &row.map(|r| text(r, 1)).unwrap_or_default(),
            row.and_then(|r| r.get::<i32, _>(2)).unwrap_or(0),
        ))
    }

    async fn ping(&self) -> Result<()> {
        let result = self.rows("SELECT 1", &[]).await.map(|_| ());
        if matches!(result, Err(Error::Connect(_))) {
            self.closed.store(true, Ordering::Relaxed);
        }
        result
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    async fn execute(&self, sql: &str, batch_size: usize) -> Result<QueryStream> {
        self.execute_with_params(sql, &[], batch_size).await
    }

    async fn execute_with_params(
        &self,
        sql: &str,
        params: &[Value],
        batch_size: usize,
    ) -> Result<QueryStream> {
        if self.read_only
            && let Err(what) = rowlens_sql::check_tsql_read_only(sql)
        {
            return Err(Error::Query(QueryError::new(format!(
                "This connection is read-only: {what} is not allowed"
            ))));
        }
        let bound = params
            .iter()
            .map(to_column_data)
            .collect::<Result<Vec<_>>>()?;
        let client = self.client.clone().lock_owned().await;
        let sql = sql.to_owned();
        let (mut tx, rx) = mpsc::channel(2);
        let (cancel_tx, cancel_rx) = oneshot::channel();
        if let Ok(mut running) = self.cancel.running.lock() {
            *running = Some(cancel_tx);
        }
        let cancel = self.cancel.clone();
        let closed = self.closed.clone();
        tokio::spawn(async move {
            let mut client = client;
            let started = Instant::now();
            let outcome = stream_query(
                &mut client,
                &sql,
                bound,
                batch_size.max(1),
                &mut tx,
                started,
                cancel_rx,
                &closed,
            )
            .await;
            if let Ok(mut running) = cancel.running.lock() {
                *running = None;
            }
            if let Err(e) = outcome {
                if matches!(e, Error::Connect(_)) {
                    closed.store(true, Ordering::Relaxed);
                }
                let _ = tx.send(Err(e)).await;
            }
        });
        Ok(rx.boxed())
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        self.cancel.clone()
    }

    async fn list_schemas(&self) -> Result<Vec<String>> {
        let rows = self
            .rows(
                "SELECT name FROM sys.schemas WHERE name NOT LIKE 'db[_]%' ORDER BY name",
                &[],
            )
            .await?;
        let mut names: Vec<String> = rows.iter().map(|r| text(r, 0)).collect();
        names.sort_by_key(|n| SYSTEM_SCHEMAS.contains(&n.to_ascii_lowercase().as_str()));
        Ok(names)
    }

    async fn list_tables(&self, schema: &str) -> Result<Vec<TableInfo>> {
        let rows = self
            .rows(
                "SELECT o.name, o.type FROM sys.objects o \
                 JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE s.name = @P1 AND o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
                 ORDER BY o.name",
                &[schema],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| TableInfo {
                schema: schema.to_owned(),
                name: text(r, 0),
                kind: if text(r, 1).trim() == "V" {
                    TableKind::View
                } else {
                    TableKind::Table
                },
            })
            .collect())
    }

    async fn list_columns(&self, schema: &str) -> Result<Vec<ColumnInfo>> {
        let rows = self
            .rows(
                "SELECT o.name, c.name, \
                 CASE \
                   WHEN ty.name IN ('varchar', 'char', 'varbinary', 'binary') THEN ty.name + '(' + \
                     CASE WHEN c.max_length = -1 THEN 'max' ELSE CAST(c.max_length AS varchar(10)) END + ')' \
                   WHEN ty.name IN ('nvarchar', 'nchar') THEN ty.name + '(' + \
                     CASE WHEN c.max_length = -1 THEN 'max' ELSE CAST(c.max_length / 2 AS varchar(10)) END + ')' \
                   WHEN ty.name IN ('decimal', 'numeric') THEN ty.name + '(' + \
                     CAST(c.precision AS varchar(5)) + ',' + CAST(c.scale AS varchar(5)) + ')' \
                   WHEN ty.name IN ('datetime2', 'datetimeoffset', 'time') THEN ty.name + '(' + \
                     CAST(c.scale AS varchar(5)) + ')' \
                   ELSE ty.name END, \
                 CAST(c.is_nullable AS int), \
                 CAST(CASE WHEN EXISTS ( \
                   SELECT 1 FROM sys.index_columns ic \
                   JOIN sys.indexes i ON i.object_id = ic.object_id AND i.index_id = ic.index_id \
                   WHERE i.is_primary_key = 1 AND ic.object_id = c.object_id \
                     AND ic.column_id = c.column_id) THEN 1 ELSE 0 END AS int) \
                 FROM sys.columns c \
                 JOIN sys.objects o ON o.object_id = c.object_id \
                 JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 JOIN sys.types ty ON ty.user_type_id = c.user_type_id \
                 WHERE s.name = @P1 AND o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
                 ORDER BY o.name, c.column_id",
                &[schema],
            )
            .await?;
        let columns = rows
            .iter()
            .map(|r| ColumnInfo {
                table: text(r, 0),
                name: text(r, 1),
                type_name: text(r, 2),
                nullable: r.get::<i32, _>(3).unwrap_or(1) != 0,
                primary_key: r.get::<i32, _>(4).unwrap_or(0) != 0,
                foreign_key: None,
            })
            .collect();
        Ok(crate::with_foreign_keys(self, schema, columns).await)
    }

    async fn list_foreign_keys(&self, schema: &str) -> Result<Vec<ForeignKeyInfo>> {
        let rows = self
            .rows(
                "SELECT fk.name, po.name, pc.name, rs.name, ro.name, rc.name \
                 FROM sys.foreign_key_columns fkc \
                 JOIN sys.foreign_keys fk ON fk.object_id = fkc.constraint_object_id \
                 JOIN sys.objects po ON po.object_id = fkc.parent_object_id \
                 JOIN sys.schemas ps ON ps.schema_id = po.schema_id \
                 JOIN sys.columns pc ON pc.object_id = fkc.parent_object_id \
                   AND pc.column_id = fkc.parent_column_id \
                 JOIN sys.objects ro ON ro.object_id = fkc.referenced_object_id \
                 JOIN sys.schemas rs ON rs.schema_id = ro.schema_id \
                 JOIN sys.columns rc ON rc.object_id = fkc.referenced_object_id \
                   AND rc.column_id = fkc.referenced_column_id \
                 WHERE ps.name = @P1 \
                 ORDER BY fk.name, fkc.constraint_column_id",
                &[schema],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ForeignKeyInfo {
                constraint_name: text(r, 0),
                source_table: text(r, 1),
                source_column: text(r, 2),
                target_schema: text(r, 3),
                target_table: text(r, 4),
                target_column: text(r, 5),
            })
            .collect())
    }

    async fn current_schema(&self) -> Result<Option<String>> {
        let rows = self.rows("SELECT SCHEMA_NAME()", &[]).await?;
        Ok(rows.first().map(|r| text(r, 0)).filter(|s| !s.is_empty()))
    }

    async fn list_databases(&self) -> Result<Vec<String>> {
        let rows = self
            .rows(
                "SELECT name FROM sys.databases \
                 WHERE state = 0 AND HAS_DBACCESS(name) = 1 ORDER BY name",
                &[],
            )
            .await?;
        let mut names: Vec<String> = rows.iter().map(|r| text(r, 0)).collect();
        names.sort_by_key(|n| SYSTEM_DATABASES.contains(&n.to_ascii_lowercase().as_str()));
        Ok(names)
    }

    async fn current_database(&self) -> Result<Option<String>> {
        let rows = self.rows("SELECT DB_NAME()", &[]).await?;
        Ok(rows.first().map(|r| text(r, 0)).filter(|s| !s.is_empty()))
    }

    fn quote_ident(&self, ident: &str) -> String {
        format!("[{}]", ident.replace(']', "]]"))
    }

    fn begin_statement(&self) -> &'static str {
        "BEGIN TRANSACTION"
    }
}

/// `SQL Server 2022 (16.0.4165.4, Developer Edition)`, `Azure SQL Database`.
fn version_label(version: &str, edition: &str, engine_edition: i32) -> String {
    match engine_edition {
        5 => return "Azure SQL Database".into(),
        8 => return "Azure SQL Managed Instance".into(),
        _ => {}
    }
    let year = match version
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok())
    {
        Some(17) => " 2025",
        Some(16) => " 2022",
        Some(15) => " 2019",
        Some(14) => " 2017",
        Some(13) => " 2016",
        Some(12) => " 2014",
        Some(11) => " 2012",
        _ => "",
    };
    match (version.is_empty(), edition.is_empty()) {
        (true, _) => format!("SQL Server{year}"),
        (false, true) => format!("SQL Server{year} ({version})"),
        (false, false) => format!("SQL Server{year} ({version}, {edition})"),
    }
}

fn to_column_data(v: &Value) -> Result<ColumnData<'static>> {
    use std::borrow::Cow;
    Ok(match v {
        Value::Null => ColumnData::String(None),
        Value::Bool(b) => ColumnData::Bit(Some(*b)),
        Value::Int(i) => ColumnData::I64(Some(*i)),
        Value::Float(f) => ColumnData::F64(Some(*f)),
        // Exact decimals and text travel as strings; the server converts them
        // to the column type.
        Value::Decimal(s) | Value::Text(s) | Value::Json(s) => {
            ColumnData::String(Some(Cow::Owned(s.clone())))
        }
        Value::Bytes(b) => ColumnData::Binary(Some(Cow::Owned(b.clone()))),
        Value::Unsupported(ty) => {
            return Err(Error::Query(QueryError::new(format!(
                "cannot bind a value of unsupported type {ty}"
            ))));
        }
    })
}

/// Stream the first result set of `sql` in batches. Stops early, and sends an
/// attention signal, when `cancel_rx` fires.
/// Resolves to `true` when the cancel signal fires. Never resolves once the
/// sender is gone without having fired.
async fn cancel_fired(rx: &mut Option<oneshot::Receiver<()>>) -> bool {
    if let Some(r) = rx.as_mut() {
        if r.await.is_ok() {
            return true;
        }
        *rx = None;
    }
    std::future::pending().await
}

#[allow(clippy::too_many_arguments)]
async fn stream_query(
    client: &mut Client,
    sql: &str,
    params: Vec<ColumnData<'static>>,
    batch_size: usize,
    tx: &mut mpsc::Sender<Result<QueryEvent>>,
    started: Instant,
    cancel_rx: oneshot::Receiver<()>,
    closed: &AtomicBool,
) -> Result<()> {
    let mut cancel_rx = Some(cancel_rx);
    let mut cancelled = false;
    let mut columns_sent = false;
    let mut receiver_alive = true;
    let mut batch: Vec<Row> = Vec::with_capacity(batch_size);
    let mut total: u64 = 0;
    let mut last_flush = Instant::now();

    {
        // Opening the stream waits for the first result metadata, which a
        // statement such as WAITFOR or a long aggregate sends only when it is
        // done, so the cancel signal must be able to interrupt this too.
        let open = async {
            if params.is_empty() {
                client.simple_query(sql).await
            } else {
                let mut query = tiberius::Query::new(sql);
                for p in params {
                    query.bind(p);
                }
                query.query(client).await
            }
        };
        tokio::pin!(open);
        let opened = tokio::select! {
            stream = &mut open => Some(stream.map_err(map_error)?),
            true = cancel_fired(&mut cancel_rx) => None,
        };
        if opened.is_none() {
            // `open` borrows the client until the end of this block; the
            // attention signal is sent right after it.
            cancelled = true;
        }
        if let Some(mut stream) = opened {
            // Only the first result set is shown; the rest is read and dropped so
            // the connection stays usable.
            let mut first_set_done = false;
            loop {
                let item = tokio::select! {
                    item = stream.try_next() => item.map_err(map_error)?,
                    true = cancel_fired(&mut cancel_rx) => {
                        cancelled = true;
                        break;
                    }
                };
                match item {
                    None => break,
                    Some(QueryItem::Metadata(meta)) => {
                        if columns_sent {
                            first_set_done = true;
                            continue;
                        }
                        let event = QueryEvent::Columns(
                            meta.columns()
                                .iter()
                                .map(|c| Column {
                                    name: c.name().to_owned(),
                                    type_name: type_name(c.column_type()),
                                })
                                .collect(),
                        );
                        receiver_alive = tx.send(Ok(event)).await.is_ok();
                        columns_sent = true;
                    }
                    Some(QueryItem::Row(row)) => {
                        if first_set_done || !receiver_alive {
                            continue;
                        }
                        total += 1;
                        batch.push(row.cells().map(|(_, data)| decode(data)).collect());
                        if batch.len() >= batch_size || last_flush.elapsed() >= FLUSH_INTERVAL {
                            let full =
                                std::mem::replace(&mut batch, Vec::with_capacity(batch_size));
                            receiver_alive = tx.send(Ok(QueryEvent::Rows(full))).await.is_ok();
                            last_flush = Instant::now();
                        }
                    }
                }
            }
        }
    }

    if cancelled {
        match client.cancel_query().await {
            Ok(_) => {}
            // Some servers (Azure SQL Edge) end a request cancelled before its
            // first result with a message that has no attention-flagged DONE.
            // But a second message (the acknowledgement proper) may still be
            // on its way and would answer the next statement, so the session
            // is retired: the next statement opens a new one.
            Err(tiberius::error::Error::Protocol(m)) if m.contains("Attention") => {
                closed.store(true, Ordering::Relaxed);
            }
            Err(e) => return Err(map_error(e)),
        }
        return Err(Error::Cancelled);
    }
    if !receiver_alive {
        return Ok(());
    }
    if !columns_sent {
        // A statement without a result set: report what it changed.
        let _ = tx.send(Ok(QueryEvent::Columns(Vec::new()))).await;
        total = match client.simple_query("SELECT @@ROWCOUNT").await {
            Ok(stream) => stream
                .into_first_result()
                .await
                .ok()
                .and_then(|rows| rows.first().and_then(|r| r.get::<i32, _>(0)))
                .map_or(0, |n| u64::try_from(n).unwrap_or(0)),
            Err(_) => 0,
        };
    }
    if !batch.is_empty() {
        let _ = tx.send(Ok(QueryEvent::Rows(batch))).await;
    }
    let _ = tx
        .send(Ok(QueryEvent::Done {
            rows_affected: Some(total),
            elapsed: started.elapsed(),
        }))
        .await;
    Ok(())
}

fn type_name(t: tiberius::ColumnType) -> String {
    use tiberius::ColumnType as T;
    match t {
        T::Bit | T::Bitn => "bit",
        T::Int1 => "tinyint",
        T::Int2 => "smallint",
        T::Int4 => "int",
        T::Int8 => "bigint",
        T::Intn => "int",
        T::Float4 => "real",
        T::Float8 | T::Floatn => "float",
        T::Money | T::Money4 => "money",
        T::Decimaln | T::Numericn => "decimal",
        T::Datetime | T::Datetimen => "datetime",
        T::Datetime4 => "smalldatetime",
        T::Datetime2 => "datetime2",
        T::DatetimeOffsetn => "datetimeoffset",
        T::Daten => "date",
        T::Timen => "time",
        T::Guid => "uniqueidentifier",
        T::BigVarChar => "varchar",
        T::BigChar => "char",
        T::NVarchar => "nvarchar",
        T::NChar => "nchar",
        T::BigVarBin => "varbinary",
        T::BigBinary => "binary",
        T::Text => "text",
        T::NText => "ntext",
        T::Image => "image",
        T::Xml => "xml",
        T::Udt => "udt",
        T::SSVariant => "sql_variant",
        T::Null => "null",
    }
    .into()
}

fn decode(data: &ColumnData<'static>) -> Value {
    match data {
        ColumnData::U8(v) => v.map_or(Value::Null, |n| Value::Int(i64::from(n))),
        ColumnData::I16(v) => v.map_or(Value::Null, |n| Value::Int(i64::from(n))),
        ColumnData::I32(v) => v.map_or(Value::Null, |n| Value::Int(i64::from(n))),
        ColumnData::I64(v) => v.map_or(Value::Null, Value::Int),
        // `REAL` 1.1 is 1.1, not 1.100000023841858.
        ColumnData::F32(v) => v.map_or(Value::Null, |f| {
            Value::Float(f.to_string().parse().unwrap_or(f64::from(f)))
        }),
        ColumnData::F64(v) => v.map_or(Value::Null, Value::Float),
        ColumnData::Bit(v) => v.map_or(Value::Null, Value::Bool),
        ColumnData::String(v) => v
            .as_deref()
            .map_or(Value::Null, |s| Value::Text(s.to_owned())),
        ColumnData::Guid(v) => v.map_or(Value::Null, |g| Value::Text(g.to_string())),
        ColumnData::Binary(v) => v
            .as_deref()
            .map_or(Value::Null, |b| Value::Bytes(b.to_vec())),
        ColumnData::Numeric(v) => v.map_or(Value::Null, |n| Value::Decimal(numeric_text(n))),
        ColumnData::Xml(v) => v
            .as_deref()
            .map_or(Value::Null, |x| Value::Text(x.to_string())),
        ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => {
            match NaiveDateTime::from_sql(data) {
                Ok(Some(d)) => Value::Text(format_datetime(&d)),
                _ => Value::Null,
            }
        }
        ColumnData::Date(_) => match NaiveDate::from_sql(data) {
            Ok(Some(d)) => Value::Text(d.format("%Y-%m-%d").to_string()),
            _ => Value::Null,
        },
        ColumnData::Time(_) => match NaiveTime::from_sql(data) {
            Ok(Some(t)) => Value::Text(format!(
                "{}{}",
                t.format("%H:%M:%S"),
                fraction(t.nanosecond())
            )),
            _ => Value::Null,
        },
        ColumnData::DateTimeOffset(_) => match DateTime::<FixedOffset>::from_sql(data) {
            Ok(Some(d)) => Value::Text(format!(
                "{} {}",
                format_datetime(&d.naive_local()),
                d.format("%:z")
            )),
            _ => Value::Null,
        },
    }
}

fn format_datetime(d: &NaiveDateTime) -> String {
    format!(
        "{}{}",
        d.format("%Y-%m-%d %H:%M:%S"),
        fraction(d.nanosecond())
    )
}

/// `.5` for 500 ms: the fractional seconds without trailing zeros, or nothing.
fn fraction(nanos: u32) -> String {
    if nanos == 0 {
        return String::new();
    }
    let digits = format!("{nanos:09}");
    format!(".{}", digits.trim_end_matches('0'))
}

/// A `decimal` as its exact text, e.g. `-12.340`.
fn numeric_text(n: Numeric) -> String {
    let scale = usize::from(n.scale());
    let value = n.value();
    let digits = value.unsigned_abs().to_string();
    let sign = if value < 0 { "-" } else { "" };
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (int, frac) = padded.split_at(padded.len() - scale);
    format!("{sign}{int}.{frac}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_labelled_with_the_marketing_year() {
        assert_eq!(
            version_label("16.0.4165.4", "Developer Edition (64-bit)", 3),
            "SQL Server 2022 (16.0.4165.4, Developer Edition (64-bit))"
        );
        assert_eq!(
            version_label("14.0.1000.169", "", 2),
            "SQL Server 2017 (14.0.1000.169)"
        );
        assert_eq!(
            version_label("12.0.2000.8", "Standard", 5),
            "Azure SQL Database"
        );
        assert_eq!(version_label("", "", 8), "Azure SQL Managed Instance");
        assert_eq!(version_label("", "", 3), "SQL Server");
    }

    #[test]
    fn ssl_modes_map_to_tds_encryption() {
        assert_eq!(
            tls_policy(SslMode::Disable),
            (EncryptionLevel::NotSupported, false)
        );
        assert_eq!(tls_policy(SslMode::Prefer), (EncryptionLevel::On, true));
        assert_eq!(
            tls_policy(SslMode::Require),
            (EncryptionLevel::Required, true)
        );
        // The verify modes never trust an unknown certificate.
        assert_eq!(
            tls_policy(SslMode::VerifyCa),
            (EncryptionLevel::Required, false)
        );
        assert_eq!(
            tls_policy(SslMode::VerifyFull),
            (EncryptionLevel::Required, false)
        );
    }

    #[test]
    fn fractions_drop_trailing_zeros() {
        assert_eq!(fraction(0), "");
        assert_eq!(fraction(500_000_000), ".5");
        assert_eq!(fraction(1_230_000), ".00123");
        assert_eq!(fraction(123_456_700), ".1234567");
    }

    #[test]
    fn dates_keep_their_fraction() {
        let d = NaiveDate::from_ymd_opt(2024, 2, 29)
            .and_then(|d| d.and_hms_nano_opt(13, 5, 9, 250_000_000))
            .expect("valid");
        assert_eq!(format_datetime(&d), "2024-02-29 13:05:09.25");
    }

    #[test]
    fn numerics_print_exactly() {
        assert_eq!(numeric_text(Numeric::new_with_scale(-12340, 3)), "-12.340");
        assert_eq!(numeric_text(Numeric::new_with_scale(5, 3)), "0.005");
        assert_eq!(numeric_text(Numeric::new_with_scale(42, 0)), "42");
        assert_eq!(numeric_text(Numeric::new_with_scale(0, 2)), "0.00");
    }

    #[test]
    fn values_bind_as_tds_data() {
        assert!(matches!(
            to_column_data(&Value::Int(7)),
            Ok(ColumnData::I64(Some(7)))
        ));
        assert!(matches!(
            to_column_data(&Value::Null),
            Ok(ColumnData::String(None))
        ));
        assert!(to_column_data(&Value::Unsupported("geometry".into())).is_err());
    }
}
