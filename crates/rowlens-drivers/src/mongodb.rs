//! MongoDB driver built on the official `mongodb` crate.
//!
//! Statements are command documents in (relaxed) extended JSON, run with
//! `runCommand`: `{"find": "users", "filter": {"age": {"$gt": 18}}, "limit": 20}`.
//! A `"$db"` key picks another database for one statement. Commands that open
//! a cursor (`find`, `aggregate`, `listCollections`, …) stream their documents
//! as rows of `_id` and `document` (the document as JSON); any other command
//! returns its reply as one `result` row.
//!
//! Every database of the server is its own session, like PostgreSQL, so the
//! explorer shows the connection's database, and "show all databases" lists
//! the rest. Collections are listed as tables; a collection has the two
//! pseudo-columns above.
//!
//! Limits: there are no multi-statement transactions here, and cancelling
//! stops waiting for the reply (and closes the cursor) instead of killing the
//! operation on the server.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::channel::mpsc;
use futures::{SinkExt, StreamExt, TryStreamExt};
use mongodb::bson::{Bson, Document, doc};
use mongodb::options::{ClientOptions, Credential, ServerAddress, Tls, TlsOptions};
use mongodb::{Client, error::ErrorKind};
use rowlens_core::{
    CancelHandle, Column, ColumnInfo, Connection, ConnectionConfig, Driver, DriverKind, Error,
    QueryError, QueryEvent, QueryStream, Result, Row, SslMode, TableInfo, TableKind, Value,
};
use tokio::sync::oneshot;

const FLUSH_INTERVAL: Duration = Duration::from_millis(50);
const DEFAULT_DATABASE: &str = "test";

/// Commands a read-only connection may run.
const READ_ONLY_COMMANDS: &[&str] = &[
    "find",
    "aggregate",
    "count",
    "distinct",
    "getmore",
    "killcursors",
    "listcollections",
    "listdatabases",
    "listindexes",
    "ping",
    "buildinfo",
    "collstats",
    "dbstats",
    "hello",
    "ismaster",
    "serverstatus",
    "hostinfo",
    "connectionstatus",
    "whatsmyuri",
    "explain",
];

pub struct MongoDriver;

#[async_trait]
impl Driver for MongoDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::MongoDb
    }

    async fn connect(&self, config: &ConnectionConfig) -> Result<Arc<dyn Connection>> {
        config.validate()?;
        let timeout = Duration::from_secs(
            config
                .option("connect_timeout")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10),
        );
        let client = Client::with_options(client_options(config, timeout)?).map_err(map_error)?;
        let database = config
            .database
            .clone()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| DEFAULT_DATABASE.into());
        // Fail now, with the server's own message, rather than at the first query.
        client
            .database(&database)
            .run_command(doc! { "ping": 1 })
            .await
            .map_err(connect_error)?;
        Ok(Arc::new(MongoConnection {
            client,
            database,
            read_only: config.read_only,
            closed: Arc::new(AtomicBool::new(false)),
            running: Arc::new(std::sync::Mutex::new(None)),
        }))
    }
}

fn client_options(config: &ConnectionConfig, timeout: Duration) -> Result<ClientOptions> {
    let (host, port) = match config.socket_override {
        Some(addr) => (addr.ip().to_string(), addr.port()),
        None => (
            config.host.clone(),
            config.port_or_default().unwrap_or(27017),
        ),
    };
    let mut opts = ClientOptions::default();
    opts.hosts = vec![ServerAddress::Tcp {
        host,
        port: Some(port),
    }];
    opts.app_name = Some("Rowlens".into());
    opts.connect_timeout = Some(timeout);
    opts.server_selection_timeout = Some(timeout);
    // One host is one server: do not wander off to the addresses a replica set
    // announces (a container's internal name is not reachable from here).
    opts.direct_connection = Some(config.option("direct") != Some("false"));
    if let Some(user) = config.user.as_deref().filter(|u| !u.is_empty()) {
        opts.credential = Some(
            Credential::builder()
                .username(user.to_owned())
                .password(config.password.clone())
                .source(config.option("auth_source").unwrap_or("admin").to_owned())
                .build(),
        );
    }
    if let Some(set) = config.option("replica_set") {
        opts.repl_set_name = Some(set.to_owned());
    }
    if let Some(tls) = tls_options(config) {
        opts.tls = Some(Tls::Enabled(tls));
    }
    Ok(opts)
}

/// `None` for plain text. `Prefer` is plain too: a local MongoDB listens
/// without TLS, and a hosted one needs `require` or stricter.
fn tls_options(config: &ConnectionConfig) -> Option<TlsOptions> {
    let verify = match config.ssl_mode {
        SslMode::Disable | SslMode::Prefer => return None,
        SslMode::Require => false,
        // rustls checks the chain and the host name together.
        SslMode::VerifyCa | SslMode::VerifyFull => true,
    };
    let mut tls = TlsOptions::default();
    tls.allow_invalid_certificates = Some(!verify);
    tls.ca_file_path = config.ssl_root_cert.clone();
    Some(tls)
}

fn connect_error(e: mongodb::error::Error) -> Error {
    match map_error(e) {
        Error::Query(q) => Error::Connect(q.message),
        other => other,
    }
}

fn map_error(e: mongodb::error::Error) -> Error {
    match e.kind.as_ref() {
        ErrorKind::Command(c) => Error::Query(QueryError {
            message: c.message.clone(),
            code: Some(format!("{} {}", c.code, c.code_name).trim().to_owned()),
            position: None,
            detail: None,
            hint: None,
        }),
        ErrorKind::ServerSelection { .. } => Error::Connect(
            "no MongoDB server answered: check that it is running and the host and port are right"
                .into(),
        ),
        ErrorKind::Authentication { .. } => {
            Error::Connect("authentication failed: check the user, password and database".into())
        }
        ErrorKind::DnsResolve { .. } => Error::Connect("the host name was not found".into()),
        ErrorKind::Io(_) | ErrorKind::ConnectionPoolCleared { .. } => {
            Error::Connect("the connection to the server was lost".into())
        }
        _ => Error::Query(QueryError::new(e.to_string())),
    }
}

pub struct MongoConnection {
    client: Client,
    database: String,
    read_only: bool,
    closed: Arc<AtomicBool>,
    running: Arc<std::sync::Mutex<Option<oneshot::Sender<()>>>>,
}

struct Cancel {
    running: Arc<std::sync::Mutex<Option<oneshot::Sender<()>>>>,
}

#[async_trait]
impl CancelHandle for Cancel {
    async fn cancel(&self) -> Result<()> {
        let sender = self.running.lock().ok().and_then(|mut r| r.take());
        if let Some(sender) = sender {
            let _ = sender.send(());
        }
        Ok(())
    }
}

/// A statement parsed into its command document and target database.
#[derive(Debug, PartialEq)]
struct Command {
    name: String,
    database: Option<String>,
    doc: Document,
}

/// Parse a statement: one JSON object whose first key is the command.
fn parse_command(text: &str) -> Result<Command> {
    let hint = || {
        Error::Query(QueryError::new(
            "A MongoDB statement is one JSON command document, e.g. \
             {\"find\": \"users\", \"filter\": {}, \"limit\": 20}",
        ))
    };
    let json: serde_json::Value = serde_json::from_str(text.trim()).map_err(|e| {
        Error::Query(QueryError {
            message: format!("invalid JSON: {e}"),
            ..QueryError::new("")
        })
    })?;
    if !json.is_object() {
        return Err(hint());
    }
    let Bson::Document(mut doc) = Bson::try_from(json)
        .map_err(|e| Error::Query(QueryError::new(format!("invalid extended JSON: {e}"))))?
    else {
        return Err(hint());
    };
    let database = match doc.remove("$db") {
        Some(Bson::String(db)) => Some(db),
        Some(_) => {
            return Err(Error::Query(QueryError::new("\"$db\" must be a string")));
        }
        None => None,
    };
    let name = doc.keys().next().cloned().ok_or_else(hint)?;
    Ok(Command {
        name,
        database,
        doc,
    })
}

/// Whether `command` only reads. `aggregate` writes when its pipeline ends in
/// `$out` or `$merge`.
fn is_read_only(command: &Command) -> bool {
    let name = command.name.to_ascii_lowercase();
    if !READ_ONLY_COMMANDS.contains(&name.as_str()) {
        return false;
    }
    if name == "aggregate"
        && let Some(Bson::Array(stages)) = command.doc.get("pipeline")
    {
        return !stages.iter().any(|s| {
            matches!(s, Bson::Document(d) if d.contains_key("$out") || d.contains_key("$merge"))
        });
    }
    true
}

/// Commands that open a cursor take a batch size; give them ours unless the
/// statement chose one.
fn with_batch_size(command: &mut Command, batch_size: usize) {
    let size = i64::try_from(batch_size).unwrap_or(i64::MAX).max(1);
    match command.name.to_ascii_lowercase().as_str() {
        "find" | "listindexes" if !command.doc.contains_key("batchSize") => {
            command.doc.insert("batchSize", size);
        }
        "aggregate" | "listcollections" => match command.doc.get_mut("cursor") {
            Some(Bson::Document(cursor)) => {
                if !cursor.contains_key("batchSize") {
                    cursor.insert("batchSize", size);
                }
            }
            _ => {
                command.doc.insert("cursor", doc! { "batchSize": size });
            }
        },
        _ => {}
    }
}

/// `_id` as a grid cell: ObjectIds and strings as text, integers as numbers.
fn id_value(id: Option<&Bson>) -> Value {
    match id {
        None => Value::Null,
        Some(Bson::ObjectId(oid)) => Value::Text(oid.to_hex()),
        Some(Bson::String(s)) => Value::Text(s.clone()),
        Some(Bson::Int32(i)) => Value::Int(i64::from(*i)),
        Some(Bson::Int64(i)) => Value::Int(*i),
        Some(other) => Value::Text(to_json(other.clone())),
    }
}

fn to_json(value: Bson) -> String {
    value.into_relaxed_extjson().to_string()
}

fn doc_row(doc: Document) -> Row {
    vec![
        id_value(doc.get("_id")),
        Value::Json(to_json(Bson::Document(doc))),
    ]
}

fn as_i64(b: Option<&Bson>) -> Option<i64> {
    match b? {
        Bson::Int32(i) => Some(i64::from(*i)),
        Bson::Int64(i) => Some(*i),
        Bson::Double(d) => Some(*d as i64),
        _ => None,
    }
}

#[async_trait]
impl Connection for MongoConnection {
    fn kind(&self) -> DriverKind {
        DriverKind::MongoDb
    }

    async fn server_version(&self) -> Result<String> {
        let reply = self
            .client
            .database("admin")
            .run_command(doc! { "buildInfo": 1 })
            .await
            .map_err(map_error)?;
        Ok(format!(
            "MongoDB {}",
            reply.get_str("version").unwrap_or("(unknown version)")
        ))
    }

    async fn ping(&self) -> Result<()> {
        self.client
            .database("admin")
            .run_command(doc! { "ping": 1 })
            .await
            .map(|_| ())
            .map_err(map_error)
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    async fn execute(&self, sql: &str, batch_size: usize) -> Result<QueryStream> {
        let mut command = parse_command(sql)?;
        if self.read_only && !is_read_only(&command) {
            return Err(Error::Query(QueryError::new(format!(
                "this connection is read-only; `{}` would change data",
                command.name
            ))));
        }
        let batch_size = batch_size.max(1);
        with_batch_size(&mut command, batch_size);
        let db = self
            .client
            .database(command.database.as_deref().unwrap_or(&self.database));
        let (mut tx, rx) = mpsc::channel(2);
        let (cancel_tx, cancel_rx) = oneshot::channel();
        if let Ok(mut running) = self.running.lock() {
            *running = Some(cancel_tx);
        }
        let running = self.running.clone();
        let closed = self.closed.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            let outcome = run(&db, command, batch_size, &mut tx, started, cancel_rx).await;
            if let Ok(mut running) = running.lock() {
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
        Arc::new(Cancel {
            running: self.running.clone(),
        })
    }

    /// A database has no schemas: its one "schema" is its own name.
    async fn list_schemas(&self) -> Result<Vec<String>> {
        Ok(vec![self.database.clone()])
    }

    async fn list_tables(&self, schema: &str) -> Result<Vec<TableInfo>> {
        let mut cursor = self
            .client
            .database(schema)
            .list_collections()
            .await
            .map_err(map_error)?;
        let mut out = Vec::new();
        while let Some(spec) = cursor.try_next().await.map_err(map_error)? {
            if spec.name.starts_with("system.") {
                continue;
            }
            out.push(TableInfo {
                schema: schema.to_owned(),
                kind: match spec.collection_type {
                    mongodb::results::CollectionType::View => TableKind::View,
                    _ => TableKind::Table,
                },
                name: spec.name,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// Every collection has the same two pseudo-columns.
    async fn list_columns(&self, schema: &str) -> Result<Vec<ColumnInfo>> {
        let tables = self.list_tables(schema).await?;
        Ok(tables
            .into_iter()
            .flat_map(|t| {
                [
                    ColumnInfo {
                        table: t.name.clone(),
                        name: "_id".into(),
                        type_name: "any".into(),
                        nullable: false,
                        primary_key: true,
                        foreign_key: None,
                    },
                    ColumnInfo {
                        table: t.name,
                        name: "document".into(),
                        type_name: "json".into(),
                        nullable: false,
                        primary_key: false,
                        foreign_key: None,
                    },
                ]
            })
            .collect())
    }

    async fn current_schema(&self) -> Result<Option<String>> {
        Ok(Some(self.database.clone()))
    }

    async fn list_databases(&self) -> Result<Vec<String>> {
        let mut names = self.client.list_database_names().await.map_err(map_error)?;
        names.sort_by_key(|n| matches!(n.as_str(), "admin" | "config" | "local"));
        Ok(names)
    }

    async fn current_database(&self) -> Result<Option<String>> {
        Ok(Some(self.database.clone()))
    }

    /// Collection and database names are JSON strings here.
    fn quote_ident(&self, ident: &str) -> String {
        serde_json::to_string(ident).unwrap_or_else(|_| format!("\"{ident}\""))
    }

    fn begin_statement(&self) -> &'static str {
        // MongoDB transactions need a session and a replica set; not offered.
        "{\"ping\": 1}"
    }
}

/// Run `command` and send its result. Stops early when `cancel_rx` fires.
async fn run(
    db: &mongodb::Database,
    command: Command,
    batch_size: usize,
    tx: &mut mpsc::Sender<Result<QueryEvent>>,
    started: Instant,
    mut cancel_rx: oneshot::Receiver<()>,
) -> Result<()> {
    let reply = tokio::select! {
        reply = db.run_command(command.doc) => reply.map_err(map_error)?,
        Ok(()) = &mut cancel_rx => return Err(Error::Cancelled),
    };
    let Some(Bson::Document(cursor)) = reply.get("cursor") else {
        // Not a cursor: the reply is the result.
        let affected = as_i64(reply.get("n")).and_then(|n| u64::try_from(n).ok());
        let row = vec![Value::Json(to_json(Bson::Document(reply)))];
        let _ = tx
            .send(Ok(QueryEvent::Columns(vec![Column {
                name: "result".into(),
                type_name: "json".into(),
            }])))
            .await;
        let _ = tx.send(Ok(QueryEvent::Rows(vec![row]))).await;
        let _ = tx
            .send(Ok(QueryEvent::Done {
                rows_affected: affected,
                elapsed: started.elapsed(),
            }))
            .await;
        return Ok(());
    };

    let mut id = as_i64(cursor.get("id")).unwrap_or(0);
    let namespace = cursor.get_str("ns").unwrap_or_default().to_owned();
    let collection = namespace
        .split_once('.')
        .map_or(namespace.as_str(), |(_, c)| c)
        .to_owned();
    let mut batch_docs: Vec<Bson> = match cursor.get("firstBatch") {
        Some(Bson::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let mut alive = tx
        .send(Ok(QueryEvent::Columns(vec![
            Column {
                name: "_id".into(),
                type_name: "any".into(),
            },
            Column {
                name: "document".into(),
                type_name: "json".into(),
            },
        ])))
        .await
        .is_ok();
    let (mut pending, mut total, mut last_flush): (Vec<Row>, u64, Instant) =
        (Vec::new(), 0, Instant::now());
    while alive {
        for b in batch_docs.drain(..) {
            if let Bson::Document(d) = b {
                total += 1;
                pending.push(doc_row(d));
                if pending.len() >= batch_size || last_flush.elapsed() >= FLUSH_INTERVAL {
                    let full = std::mem::take(&mut pending);
                    alive = tx.send(Ok(QueryEvent::Rows(full))).await.is_ok();
                    last_flush = Instant::now();
                    if !alive {
                        break;
                    }
                }
            }
        }
        if id == 0 || !alive {
            break;
        }
        let more = db.run_command(doc! {
            "getMore": id,
            "collection": &collection,
            "batchSize": i64::try_from(batch_size).unwrap_or(i64::MAX),
        });
        let reply = tokio::select! {
            reply = more => reply.map_err(map_error),
            Ok(()) = &mut cancel_rx => {
                kill_cursor(db, &collection, id).await;
                return Err(Error::Cancelled);
            }
        }?;
        let Some(Bson::Document(next)) = reply.get("cursor") else {
            break;
        };
        id = as_i64(next.get("id")).unwrap_or(0);
        batch_docs = match next.get("nextBatch") {
            Some(Bson::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
    }
    if !alive && id != 0 {
        kill_cursor(db, &collection, id).await;
    }
    if alive {
        if !pending.is_empty() {
            let _ = tx.send(Ok(QueryEvent::Rows(pending))).await;
        }
        let _ = tx
            .send(Ok(QueryEvent::Done {
                rows_affected: Some(total),
                elapsed: started.elapsed(),
            }))
            .await;
    }
    Ok(())
}

async fn kill_cursor(db: &mongodb::Database, collection: &str, id: i64) {
    let _ = db
        .run_command(doc! { "killCursors": collection, "cursors": [id] })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_is_one_json_command() {
        let c =
            parse_command(r#"{"find": "users", "filter": {"age": {"$gt": 18}}, "$db": "shop"}"#)
                .unwrap();
        assert_eq!(c.name, "find");
        assert_eq!(c.database.as_deref(), Some("shop"));
        assert!(!c.doc.contains_key("$db"));
        assert!(parse_command("SELECT 1").is_err());
        assert!(parse_command("[1, 2]").is_err());
        assert!(parse_command("{}").is_err());
        assert!(parse_command(r#"{"find": "u", "$db": 5}"#).is_err());
    }

    #[test]
    fn extended_json_types_are_understood() {
        let c = parse_command(
            r#"{"find": "u", "filter": {"_id": {"$oid": "65f0c0ffee0123456789abcd"}}}"#,
        )
        .unwrap();
        let filter = c.doc.get_document("filter").unwrap();
        assert!(matches!(filter.get("_id"), Some(Bson::ObjectId(_))));
    }

    #[test]
    fn read_only_connections_only_run_reads() {
        let c = |s: &str| parse_command(s).unwrap();
        assert!(is_read_only(&c(r#"{"find": "u"}"#)));
        assert!(is_read_only(&c(r#"{"FIND": "u"}"#)));
        assert!(is_read_only(&c(
            r#"{"aggregate": "u", "pipeline": [{"$match": {}}]}"#
        )));
        assert!(!is_read_only(&c(
            r#"{"aggregate": "u", "pipeline": [{"$out": "x"}]}"#
        )));
        assert!(!is_read_only(&c(
            r#"{"aggregate": "u", "pipeline": [{"$merge": {"into": "x"}}]}"#
        )));
        for write in [
            "insert",
            "update",
            "delete",
            "drop",
            "dropDatabase",
            "createIndexes",
            "eval",
        ] {
            assert!(
                !is_read_only(&c(&format!(r#"{{"{write}": "u"}}"#))),
                "{write}"
            );
        }
    }

    #[test]
    fn cursor_commands_get_the_batch_size() {
        let mut c = parse_command(r#"{"find": "u"}"#).unwrap();
        with_batch_size(&mut c, 50);
        assert_eq!(as_i64(c.doc.get("batchSize")), Some(50));
        let mut c = parse_command(r#"{"find": "u", "batchSize": 7}"#).unwrap();
        with_batch_size(&mut c, 50);
        assert_eq!(as_i64(c.doc.get("batchSize")), Some(7));
        let mut c = parse_command(r#"{"aggregate": "u", "pipeline": []}"#).unwrap();
        with_batch_size(&mut c, 50);
        assert_eq!(
            as_i64(c.doc.get_document("cursor").unwrap().get("batchSize")),
            Some(50)
        );
        let mut c = parse_command(r#"{"insert": "u", "documents": []}"#).unwrap();
        with_batch_size(&mut c, 50);
        assert!(!c.doc.contains_key("batchSize") && !c.doc.contains_key("cursor"));
    }

    #[test]
    fn ids_become_readable_cells() {
        let oid = mongodb::bson::oid::ObjectId::parse_str("65f0c0ffee0123456789abcd").unwrap();
        assert_eq!(
            id_value(Some(&Bson::ObjectId(oid))),
            Value::Text("65f0c0ffee0123456789abcd".into())
        );
        assert_eq!(id_value(Some(&Bson::Int32(7))), Value::Int(7));
        assert_eq!(
            id_value(Some(&Bson::String("k".into()))),
            Value::Text("k".into())
        );
        assert_eq!(id_value(None), Value::Null);
    }

    #[test]
    fn tls_is_opt_in() {
        let mut c = ConnectionConfig::new(DriverKind::MongoDb);
        c.ssl_mode = SslMode::Disable;
        assert!(tls_options(&c).is_none());
        c.ssl_mode = SslMode::Prefer;
        assert!(tls_options(&c).is_none());
        c.ssl_mode = SslMode::Require;
        let t = tls_options(&c).unwrap();
        assert_eq!(t.allow_invalid_certificates, Some(true));
        c.ssl_mode = SslMode::VerifyFull;
        let t = tls_options(&c).unwrap();
        assert_eq!(t.allow_invalid_certificates, Some(false));
    }
}
