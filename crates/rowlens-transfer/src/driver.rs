//! Source and sink over a [`rowlens_core::Connection`].

use std::collections::VecDeque;
use std::sync::Arc;

use async_trait::async_trait;
use futures::StreamExt;
use rowlens_core::{
    Column, Connection, DriverKind, Error, QueryEvent, QueryStream, Result, Row, Savepoint, Value,
};

use crate::{Conversion, ErrorPolicy, ImportMode, RowError, RowSink, RowSource, mismatch};

/// Rows of a query, streamed from the server in batches (never the whole
/// result in memory).
///
/// Use a different connection than the sink's: a MySQL connection is busy
/// for as long as its result streams.
pub struct DriverSource {
    conn: Arc<dyn Connection>,
    sql: String,
    params: Vec<Value>,
    fetch_size: usize,
    stream: Option<QueryStream>,
    columns: Option<Vec<Column>>,
    buffer: VecDeque<Row>,
    done: bool,
}

impl DriverSource {
    /// Rows of `sql` (bound with `params`, see
    /// [`Connection::execute_with_params`]).
    pub fn query(conn: Arc<dyn Connection>, sql: impl Into<String>, params: Vec<Value>) -> Self {
        Self {
            conn,
            sql: sql.into(),
            params,
            fetch_size: 1000,
            stream: None,
            columns: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Every row of `schema.table` (or `table` in the current schema).
    pub fn table(conn: Arc<dyn Connection>, schema: Option<&str>, table: &str) -> Self {
        let name = qualified(&*conn, schema, table);
        Self::query(conn, format!("SELECT * FROM {name}"), Vec::new())
    }

    /// Rows the driver fetches per round-trip (default 1000).
    pub fn with_fetch_size(mut self, rows: usize) -> Self {
        self.fetch_size = rows.max(1);
        self
    }

    async fn start(&mut self) -> Result<()> {
        if self.stream.is_none() && !self.done {
            self.stream = Some(
                self.conn
                    .execute_with_params(&self.sql, &self.params, self.fetch_size)
                    .await?,
            );
        }
        Ok(())
    }

    /// Read one event; `false` at the end of the result.
    async fn pump(&mut self) -> Result<bool> {
        self.start().await?;
        let Some(stream) = self.stream.as_mut() else {
            return Ok(false);
        };
        match stream.next().await {
            Some(Ok(QueryEvent::Columns(c))) => self.columns = Some(c),
            Some(Ok(QueryEvent::Rows(rows))) => self.buffer.extend(rows),
            Some(Ok(QueryEvent::Done { .. })) | None => {
                self.done = true;
                self.stream = None;
                return Ok(false);
            }
            Some(Err(e)) => {
                self.done = true;
                self.stream = None;
                return Err(e);
            }
        }
        Ok(true)
    }
}

#[async_trait]
impl RowSource for DriverSource {
    async fn columns(&mut self) -> Result<Vec<Column>> {
        while self.columns.is_none() {
            if !self.pump().await? {
                break;
            }
        }
        self.columns
            .clone()
            .ok_or_else(|| Error::Unsupported("the statement returns no rows".into()))
    }

    async fn next_batch(&mut self, max_rows: usize) -> Result<Vec<Row>> {
        let max_rows = max_rows.max(1);
        while self.buffer.len() < max_rows && !self.done {
            if !self.pump().await? {
                break;
            }
        }
        let n = self.buffer.len().min(max_rows);
        Ok(self.buffer.drain(..n).collect())
    }
}

/// Most row errors a [`DriverSink`] keeps (the count goes on).
pub const MAX_KEPT_ERRORS: usize = 100_000;

/// Inserts rows into a table with parameterized multi-row `INSERT`s
/// ([`Connection::execute_with_params`], values are never spliced into SQL),
/// all inside one transaction: [`finish`](RowSink::finish) checks that the
/// table gained exactly the rows written before committing, and any failure
/// rolls everything back — including the `DELETE` of
/// [`ImportMode::TruncateFirst`] (a `DELETE`, not `TRUNCATE`, because MySQL's
/// `TRUNCATE` commits implicitly).
///
/// Target columns default to the source's column names.
///
/// - [`ImportMode::Upsert`] updates rows whose [key](Self::with_key_columns)
///   exists (`ON CONFLICT (key) DO UPDATE` / `ON DUPLICATE KEY UPDATE` /
///   `MERGE`); the
///   table's row count cannot verify an upsert, so it is not verified.
/// - [Conversions](Self::with_conversions) run on each value first; a value
///   that does not convert fails its row.
/// - Each statement runs inside a savepoint. When one fails, its rows are
///   retried one at a time (each in its own savepoint) to find the rows the
///   database rejects: with [`ErrorPolicy::Stop`] the first one fails the
///   transfer (its row number and the database's reason in the error), with
///   [`ErrorPolicy::Skip`] each is recorded ([`failures`](Self::failures))
///   and the import goes on — the rows written so far stay in the same
///   transaction and are committed at the end.
pub struct DriverSink {
    conn: Arc<dyn Connection>,
    table: String,
    columns: Option<Vec<String>>,
    insert_prefix: String,
    upsert_suffix: String,
    rows_per_statement: usize,
    count_before: u64,
    in_transaction: bool,
    mode: ImportMode,
    key_columns: Vec<String>,
    conversions: Option<Vec<Conversion>>,
    policy: ErrorPolicy,
    failures: Vec<RowError>,
    failed: u64,
    rows_seen: u64,
    /// SQL Server: the target columns, in insert order.
    targets: Vec<TargetColumn>,
    /// SQL Server: `SET IDENTITY_INSERT` is on for this session.
    identity_insert: bool,
}

/// What a SQL Server insert has to know about one of its columns.
#[derive(Debug, Clone, Default)]
struct TargetColumn {
    identity: bool,
    /// Type a text value is converted to by the server. A value that does not
    /// convert ends the whole transaction there, so it is tried first.
    checked: Option<String>,
    /// Type a parameter must be converted to explicitly (binary columns: a
    /// NULL travels as text, which T-SQL refuses to turn into binary).
    explicit: Option<String>,
}

impl DriverSink {
    pub fn new(conn: Arc<dyn Connection>, schema: Option<&str>, table: &str) -> Self {
        let table = qualified(&*conn, schema, table);
        Self {
            conn,
            table,
            columns: None,
            insert_prefix: String::new(),
            upsert_suffix: String::new(),
            rows_per_statement: 500,
            count_before: 0,
            in_transaction: false,
            mode: ImportMode::Append,
            key_columns: Vec::new(),
            conversions: None,
            policy: ErrorPolicy::Stop,
            failures: Vec::new(),
            failed: 0,
            rows_seen: 0,
            targets: Vec::new(),
            identity_insert: false,
        }
    }

    /// Insert into these columns instead of the source's column names.
    pub fn with_columns(mut self, columns: Vec<String>) -> Self {
        self.columns = Some(columns);
        self
    }

    /// Upper bound of rows per `INSERT` statement (default 500; lowered
    /// automatically to stay under the driver's bind parameter limit).
    pub fn with_rows_per_statement(mut self, rows: usize) -> Self {
        self.rows_per_statement = rows.max(1);
        self
    }

    /// Key columns of [`ImportMode::Upsert`] (normally the primary key;
    /// they need a unique index on the target).
    pub fn with_key_columns(mut self, keys: Vec<String>) -> Self {
        self.key_columns = keys;
        self
    }

    /// One conversion per inserted column, applied before inserting.
    pub fn with_conversions(mut self, conversions: Vec<Conversion>) -> Self {
        self.conversions = Some(conversions);
        self
    }

    pub fn with_error_policy(mut self, policy: ErrorPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Rows skipped so far (at most [`MAX_KEPT_ERRORS`]), in row order.
    pub fn failures(&self) -> &[RowError] {
        &self.failures
    }

    /// How many rows were skipped (also beyond [`MAX_KEPT_ERRORS`]).
    pub fn failed_count(&self) -> u64 {
        self.failed
    }

    async fn exec(&self, sql: &str, params: &[Value]) -> Result<(Vec<Row>, Option<u64>)> {
        let mut stream = self.conn.execute_with_params(sql, params, 1000).await?;
        let (mut rows, mut affected) = (Vec::new(), None);
        while let Some(event) = stream.next().await {
            match event? {
                QueryEvent::Rows(r) => rows.extend(r),
                QueryEvent::Done { rows_affected, .. } => affected = rows_affected,
                QueryEvent::Columns(_) => {}
            }
        }
        Ok((rows, affected))
    }

    async fn count(&self) -> Result<u64> {
        let (rows, _) = self
            .exec(&format!("SELECT COUNT(*) FROM {}", self.table), &[])
            .await?;
        match rows.first().and_then(|r| r.first()) {
            Some(Value::Int(n)) => Ok(u64::try_from(*n).unwrap_or(0)),
            Some(Value::Decimal(s) | Value::Text(s)) => s
                .parse()
                .map_err(|_| Error::Query(rowlens_core::QueryError::new("bad COUNT(*)"))),
            other => Err(Error::Query(rowlens_core::QueryError::new(format!(
                "unexpected COUNT(*) result {other:?}"
            )))),
        }
    }

    fn placeholder(&self, n: usize) -> String {
        match self.conn.kind() {
            DriverKind::Postgres => format!("${n}"),
            DriverKind::SqlServer => format!("@P{n}"),
            _ => "?".to_string(),
        }
    }

    fn max_params(&self) -> usize {
        match self.conn.kind() {
            DriverKind::Postgres | DriverKind::MySql => 65_535,
            DriverKind::Sqlite => 32_766,
            // TDS allows 2100 parameters per request, some of them taken by
            // the call itself, and one INSERT … VALUES takes at most 1000
            // rows (checked in `insert_all`).
            DriverKind::SqlServer => 2_090,
            // Not SQL targets; the app does not offer them as a destination.
            DriverKind::MongoDb | DriverKind::Redis => 1,
        }
    }

    fn width(&self) -> usize {
        self.columns.as_ref().map_or(0, Vec::len)
    }

    /// The placeholder of parameter `n`, for column `c`.
    fn parameter(&self, n: usize, c: usize) -> String {
        let p = self.placeholder(n);
        let Some(target) = self.targets.get(c) else {
            return p;
        };
        // A MERGE reads its rows from a table of values, which has no column
        // types to go by unless they are given.
        let merge = self.mode == ImportMode::Upsert;
        match (&target.explicit, &target.checked) {
            (Some(ty), _) => format!("CONVERT({ty}, {p})"),
            (None, Some(ty)) if merge => format!("CONVERT({ty}, {p})"),
            _ => p,
        }
    }

    /// Read what SQL Server needs to know about the columns `names`.
    async fn load_targets(&mut self, names: &[String]) -> Result<()> {
        let (rows, _) = self
            .exec(
                "SELECT c.name, TYPE_NAME(c.system_type_id), CAST(c.precision AS int), \
                 CAST(c.scale AS int), CAST(c.is_identity AS int) \
                 FROM sys.columns c WHERE c.object_id = OBJECT_ID(@P1)",
                &[Value::Text(self.table.clone())],
            )
            .await?;
        let text = |v: Option<&Value>| match v {
            Some(Value::Text(s)) => s.clone(),
            _ => String::new(),
        };
        let int = |v: Option<&Value>| match v {
            Some(Value::Int(i)) => *i,
            _ => 0,
        };
        self.targets = names
            .iter()
            .map(|name| {
                let Some(row) = rows
                    .iter()
                    .find(|r| text(r.first()).eq_ignore_ascii_case(name))
                else {
                    return TargetColumn::default(); // the INSERT will say so
                };
                let ty = text(row.get(1)).to_ascii_lowercase();
                let checked = match ty.as_str() {
                    "tinyint" | "smallint" | "int" | "bigint" | "bit" | "money" | "smallmoney"
                    | "float" | "real" | "date" | "datetime" | "smalldatetime"
                    | "uniqueidentifier" => Some(ty.clone()),
                    "decimal" | "numeric" => {
                        Some(format!("{ty}({}, {})", int(row.get(2)), int(row.get(3))))
                    }
                    "time" | "datetime2" | "datetimeoffset" => {
                        Some(format!("{ty}({})", int(row.get(3))))
                    }
                    _ => None,
                };
                let binary = matches!(ty.as_str(), "binary" | "varbinary" | "image");
                TargetColumn {
                    identity: int(row.get(4)) != 0,
                    checked,
                    // Without a length: a value too long must fail, not be cut.
                    explicit: binary.then(|| "varbinary(max)".to_owned()),
                }
            })
            .collect();
        Ok(())
    }

    /// Whether SQL Server still has the transaction open. Some errors end it,
    /// and what ran next would then be saved for good, statement by statement.
    async fn check_transaction(&mut self, row: u64, cause: &Error) -> Result<()> {
        if self.conn.kind() != DriverKind::SqlServer {
            return Ok(());
        }
        let (rows, _) = self.exec("SELECT @@TRANCOUNT", &[]).await?;
        if matches!(rows.first().and_then(|r| r.first()), Some(Value::Int(n)) if *n > 0) {
            return Ok(());
        }
        self.in_transaction = false;
        Err(Error::Query(rowlens_core::QueryError::new(format!(
            "SQL Server ended the import at or after row {row}, and nothing was imported: {cause}"
        ))))
    }

    /// Reject the rows holding a text SQL Server cannot convert to the type
    /// of its column, and return the others.
    async fn convertible(&mut self, rows: &[(u64, Row)]) -> Result<Vec<(u64, Row)>> {
        let mut checks = Vec::new();
        let mut params = Vec::new();
        for (r, (_, row)) in rows.iter().enumerate() {
            for (c, value) in row.iter().enumerate() {
                if let (Some(ty), Value::Text(_) | Value::Decimal(_)) =
                    (self.targets.get(c).and_then(|t| t.checked.as_ref()), value)
                {
                    params.push(value.clone());
                    let p = self.placeholder(params.len());
                    checks.push(format!(
                        "({r}, {c}, CASE WHEN TRY_CONVERT({ty}, {p}) IS NULL THEN 1 ELSE 0 END)"
                    ));
                }
            }
        }
        if checks.is_empty() {
            return Ok(rows.to_vec());
        }
        let (bad, _) = self
            .exec(
                &format!(
                    "SELECT v.r, v.c FROM (VALUES {}) v(r, c, bad) WHERE v.bad = 1 ORDER BY v.r, v.c",
                    checks.join(", ")
                ),
                &params,
            )
            .await?;
        let mut reasons: std::collections::BTreeMap<usize, String> = Default::default();
        for found in &bad {
            let (Some(Value::Int(r)), Some(Value::Int(c))) = (found.first(), found.get(1)) else {
                continue;
            };
            let (r, c) = (*r as usize, *c as usize);
            let name = self.columns.as_ref().map_or("", |names| names[c].as_str());
            let ty = self.targets[c].checked.as_deref().unwrap_or_default();
            let value: String = rows[r].1[c].display().chars().take(60).collect();
            reasons
                .entry(r)
                .or_insert_with(|| format!("column {name}: “{value}” is not a valid {ty}"));
        }
        let mut good = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            match reasons.remove(&i) {
                Some(reason) => self.reject(row.0, reason)?,
                None => good.push(row.clone()),
            }
        }
        Ok(good)
    }

    /// Leave the session as it was found (only one table may have
    /// `IDENTITY_INSERT` on).
    async fn end_identity_insert(&mut self) {
        if std::mem::take(&mut self.identity_insert) {
            let sql = format!("SET IDENTITY_INSERT {} OFF", self.table);
            if let Err(e) = self.exec(&sql, &[]).await {
                tracing::warn!("{sql}: {e}");
            }
        }
    }

    /// `INSERT … VALUES (…), (…)` for `rows` rows (plus the upsert clause).
    fn statement(&self, rows: usize) -> String {
        let width = self.width();
        let mut sql = self.insert_prefix.clone();
        let mut n = 0;
        for i in 0..rows {
            if i > 0 {
                sql.push_str(", ");
            }
            sql.push('(');
            for c in 0..width {
                if c > 0 {
                    sql.push_str(", ");
                }
                n += 1;
                sql.push_str(&self.parameter(n, c));
            }
            sql.push(')');
        }
        sql.push_str(&self.upsert_suffix);
        sql
    }

    fn upsert_clause(&self, names: &[String]) -> Result<String> {
        if self.key_columns.is_empty() {
            return Err(Error::Config(
                "an upsert needs key columns (the target has no primary key?)".into(),
            ));
        }
        for k in &self.key_columns {
            if !names.iter().any(|n| n == k) {
                return Err(Error::Config(format!(
                    "the upsert key column “{k}” is not among the imported columns"
                )));
            }
        }
        let q = |c: &String| self.conn.quote_ident(c);
        let others: Vec<&String> = names
            .iter()
            .filter(|n| !self.key_columns.contains(n))
            .collect();
        Ok(match self.conn.kind() {
            DriverKind::SqlServer => {
                let list = |prefix: &str| {
                    names
                        .iter()
                        .map(|n| format!("{prefix}{}", q(n)))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let on: Vec<String> = self
                    .key_columns
                    .iter()
                    .map(|k| format!("t.{0} = s.{0}", q(k)))
                    .collect();
                // An identity column cannot be updated.
                let sets: Vec<String> = names
                    .iter()
                    .enumerate()
                    .filter(|(i, n)| {
                        !self.key_columns.contains(n)
                            && !self.targets.get(*i).is_some_and(|t| t.identity)
                    })
                    .map(|(_, n)| format!("{0} = s.{0}", q(n)))
                    .collect();
                let update = if sets.is_empty() {
                    String::new()
                } else {
                    format!(" WHEN MATCHED THEN UPDATE SET {}", sets.join(", "))
                };
                format!(
                    ") AS s ({}) ON {}{update} WHEN NOT MATCHED THEN INSERT ({}) VALUES ({});",
                    list(""),
                    on.join(" AND "),
                    list(""),
                    list("s.")
                )
            }
            DriverKind::MySql => {
                let sets: Vec<String> = if others.is_empty() {
                    self.key_columns
                        .iter()
                        .map(|k| format!("{0} = {0}", q(k)))
                        .collect()
                } else {
                    others
                        .iter()
                        .map(|c| format!("{0} = VALUES({0})", q(c)))
                        .collect()
                };
                format!(" ON DUPLICATE KEY UPDATE {}", sets.join(", "))
            }
            _ => {
                let keys: Vec<String> = self.key_columns.iter().map(q).collect();
                if others.is_empty() {
                    format!(" ON CONFLICT ({}) DO NOTHING", keys.join(", "))
                } else {
                    let sets: Vec<String> = others
                        .iter()
                        .map(|c| format!("{0} = EXCLUDED.{0}", q(c)))
                        .collect();
                    format!(
                        " ON CONFLICT ({}) DO UPDATE SET {}",
                        keys.join(", "),
                        sets.join(", ")
                    )
                }
            }
        })
    }

    /// Record a rejected row; with [`ErrorPolicy::Stop`] it is the error.
    fn reject(&mut self, row: u64, reason: String) -> Result<()> {
        // One line (database errors carry DETAIL / HINT lines).
        let reason = reason
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if self.policy == ErrorPolicy::Stop {
            // A rejected row, not bad settings: shown as the database said it.
            return Err(Error::Query(rowlens_core::QueryError::new(format!(
                "row {row}: {reason}"
            ))));
        }
        self.failed += 1;
        if self.failures.len() < MAX_KEPT_ERRORS {
            self.failures.push(RowError { row, reason });
        }
        Ok(())
    }

    /// Cut `rows` into statements of at most `per` rows. A `MERGE` that meets
    /// the same key twice ends the transaction, so there a repeated key starts
    /// a new statement (and the last row wins, as with the other databases).
    fn statements_of<'r>(&self, rows: &'r [(u64, Row)], per: usize) -> Vec<&'r [(u64, Row)]> {
        if self.conn.kind() != DriverKind::SqlServer || self.mode != ImportMode::Upsert {
            return rows.chunks(per).collect();
        }
        let names = self.columns.as_deref().unwrap_or_default();
        let keys: Vec<usize> = self
            .key_columns
            .iter()
            .filter_map(|k| names.iter().position(|n| n == k))
            .collect();
        let mut out = Vec::new();
        let mut start = 0;
        let mut seen = std::collections::HashSet::new();
        for (i, (_, row)) in rows.iter().enumerate() {
            // Text keys usually compare without case or trailing spaces.
            let key: Vec<String> = keys
                .iter()
                .map(|&k| row[k].display().trim_end().to_lowercase())
                .collect();
            if i - start == per || seen.contains(&key) {
                out.push(&rows[start..i]);
                start = i;
                seen.clear();
            }
            seen.insert(key);
        }
        if start < rows.len() {
            out.push(&rows[start..]);
        }
        out
    }

    /// Insert `rows` in statements of at most `rows_per_statement` rows.
    async fn insert_all(&mut self, rows: &[(u64, Row)]) -> Result<u64> {
        let row_limit = if self.conn.kind() == DriverKind::SqlServer {
            1_000
        } else {
            usize::MAX
        };
        let per = self
            .rows_per_statement
            .min(row_limit)
            .min(self.max_params() / self.width().max(1))
            .max(1);
        let mut written = 0;
        for chunk in self.statements_of(rows, per) {
            if self.targets.iter().any(|t| t.checked.is_some()) {
                let good = self.convertible(chunk).await?;
                if !good.is_empty() {
                    written += self.insert(&good).await?;
                }
            } else {
                written += self.insert(chunk).await?;
            }
        }
        Ok(written)
    }

    /// Run one INSERT for `rows`, isolated in a savepoint; on failure, retry
    /// row by row. Returns the rows written.
    async fn insert(&mut self, rows: &[(u64, Row)]) -> Result<u64> {
        let sql = self.statement(rows.len());
        let params: Vec<Value> = rows.iter().flat_map(|(_, r)| r.iter().cloned()).collect();
        let batch = Savepoint::new(self.conn.kind(), "rowlens_batch");
        self.exec(&batch.begin, &[]).await?;
        match self.exec(&sql, &params).await {
            Ok((_, affected)) => {
                self.release(&batch).await?;
                Ok(if self.mode == ImportMode::Upsert {
                    rows.len() as u64
                } else {
                    affected.unwrap_or(rows.len() as u64)
                })
            }
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(batch_error) => {
                self.check_transaction(rows[0].0, &batch_error).await?;
                self.exec(&batch.rollback, &[]).await?;
                self.release(&batch).await?;
                if rows.len() == 1 {
                    self.reject(rows[0].0, batch_error.to_string())?;
                    return Ok(0);
                }
                let one = self.statement(1);
                let single = Savepoint::new(self.conn.kind(), "rowlens_row");
                let mut written = 0;
                for (n, row) in rows {
                    self.exec(&single.begin, &[]).await?;
                    match self.exec(&one, row).await {
                        Ok(_) => {
                            self.release(&single).await?;
                            written += 1;
                        }
                        Err(Error::Cancelled) => return Err(Error::Cancelled),
                        Err(e) => {
                            self.check_transaction(*n, &e).await?;
                            self.exec(&single.rollback, &[]).await?;
                            self.release(&single).await?;
                            self.reject(*n, e.to_string())?;
                        }
                    }
                }
                Ok(written)
            }
        }
    }

    async fn release(&self, savepoint: &Savepoint) -> Result<()> {
        if let Some(sql) = &savepoint.release {
            self.exec(sql, &[]).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl RowSink for DriverSink {
    async fn begin(&mut self, columns: &[Column], mode: ImportMode) -> Result<()> {
        let names: Vec<String> = match &self.columns {
            Some(c) => c.clone(),
            None => columns.iter().map(|c| c.name.clone()).collect(),
        };
        if names.is_empty() {
            return Err(Error::Config("no columns to insert".into()));
        }
        if let Some(conv) = &self.conversions
            && conv.len() != names.len()
        {
            return Err(Error::Config(format!(
                "{} conversions for {} columns",
                conv.len(),
                names.len()
            )));
        }
        self.mode = mode;
        let sql_server = self.conn.kind() == DriverKind::SqlServer;
        if sql_server {
            self.load_targets(&names).await?;
        }
        self.upsert_suffix = if mode == ImportMode::Upsert {
            self.upsert_clause(&names)?
        } else {
            String::new()
        };
        let list: Vec<String> = names.iter().map(|c| self.conn.quote_ident(c)).collect();
        self.insert_prefix = if sql_server && mode == ImportMode::Upsert {
            format!(
                "MERGE INTO {} WITH (HOLDLOCK) AS t USING (VALUES ",
                self.table
            )
        } else {
            format!("INSERT INTO {} ({}) VALUES ", self.table, list.join(", "))
        };
        self.columns = Some(names);

        self.exec(self.conn.begin_statement(), &[]).await?;
        self.in_transaction = true;
        // Rows that bring their own ids keep them.
        if self.targets.iter().any(|t| t.identity) {
            self.exec(&format!("SET IDENTITY_INSERT {} ON", self.table), &[])
                .await?;
            self.identity_insert = true;
        }
        if mode == ImportMode::TruncateFirst {
            self.exec(&format!("DELETE FROM {}", self.table), &[])
                .await?;
        }
        self.count_before = self.count().await?;
        Ok(())
    }

    async fn write_batch(&mut self, rows: &[Row]) -> Result<u64> {
        let width = self.width();
        let base = self.rows_seen;
        self.rows_seen += rows.len() as u64;
        let first_new = self.failures.len();
        let mut good: Vec<(u64, Row)> = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            let n = base + i as u64 + 1;
            if row.len() != width {
                return Err(Error::Config(format!(
                    "row {n} has {} values for {width} columns",
                    row.len()
                )));
            }
            let converted = match &self.conversions {
                None => Ok(row.clone()),
                Some(conv) => {
                    let names = self.columns.as_deref().unwrap_or_default();
                    row.iter()
                        .zip(conv)
                        .zip(names)
                        .map(|((v, c), name)| {
                            c.apply(v.clone())
                                .map_err(|e| format!("column {name}: {e}"))
                        })
                        .collect::<std::result::Result<Row, String>>()
                }
            };
            match converted {
                Ok(r) => good.push((n, r)),
                Err(reason) if self.policy == ErrorPolicy::Stop => {
                    // An earlier row the database rejects comes first.
                    self.insert_all(&good).await?;
                    return Err(self.reject(n, reason).unwrap_err());
                }
                Err(reason) => self.reject(n, reason)?,
            }
        }
        let written = self.insert_all(&good).await?;
        self.failures[first_new..].sort_by_key(|f| f.row);
        Ok(written)
    }

    async fn finish(&mut self, expected_rows: u64) -> Result<Option<u64>> {
        self.end_identity_insert().await;
        let after = self.count().await?;
        let added = after.saturating_sub(self.count_before);
        if self.mode == ImportMode::Upsert {
            // Updated rows add nothing: only an upper bound can be checked.
            if added > expected_rows {
                self.abort().await;
                return Err(mismatch(format!(
                    "{expected_rows} rows were upserted but {} gained {added}; rolled back",
                    self.table
                )));
            }
            self.exec("COMMIT", &[]).await?;
            self.in_transaction = false;
            return Ok(None);
        }
        if added != expected_rows {
            self.abort().await;
            return Err(mismatch(format!(
                "{expected_rows} rows were written but {} gained {added}; rolled back",
                self.table
            )));
        }
        self.exec("COMMIT", &[]).await?;
        self.in_transaction = false;
        Ok(Some(added))
    }

    async fn abort(&mut self) {
        self.end_identity_insert().await;
        if self.in_transaction {
            self.in_transaction = false;
            if let Err(e) = self.exec("ROLLBACK", &[]).await {
                tracing::warn!("rollback of {} failed: {e}", self.table);
            }
        }
    }
}

fn qualified(conn: &dyn Connection, schema: Option<&str>, table: &str) -> String {
    match schema {
        Some(s) if !s.is_empty() => format!("{}.{}", conn.quote_ident(s), conn.quote_ident(table)),
        _ => conn.quote_ident(table),
    }
}
