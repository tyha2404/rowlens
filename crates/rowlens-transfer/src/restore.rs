//! Streaming SQL file restore (`.sql` and `.sql.gz`).
//!
//! Reads statements incrementally from a [`BufRead`] stream so a multi-gigabyte
//! dump never has to fit in memory at once. Handles single-quoted strings
//! (`''` always; `\'` only for MySQL, where backslash escapes are on by
//! default), double-quoted identifiers, `--` line comments, `/* ... */`
//! block comments, and PostgreSQL `$$...$$` dollar-quoted bodies.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use flate2::read::GzDecoder;
use futures::StreamExt;
use rowlens_core::{Connection, DriverKind, Error, QueryError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreOptions {
    /// Wrap the restore in `BEGIN` / `COMMIT` (rolling back on error when
    /// `stop_on_error` is true).
    pub transactional: bool,
    /// Stop on the first failed statement.
    pub stop_on_error: bool,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self {
            transactional: true,
            stop_on_error: true,
        }
    }
}

#[derive(Debug, Default)]
pub struct RestoreProgress {
    pub statements_done: AtomicU64,
    pub bytes_read: AtomicU64,
    pub total_bytes: AtomicU64,
    pub errors: AtomicU64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreStats {
    pub statements_executed: u64,
    pub bytes_read: u64,
    pub failed_statements: Vec<(u64, String)>,
}

fn io_err(e: impl ToString) -> Error {
    Error::Query(QueryError::new(e.to_string()))
}

/// Counts bytes read from the underlying (possibly compressed) file, so
/// progress compares like with like against the file size.
struct CountingReader<R> {
    inner: R,
    progress: Option<Arc<RestoreProgress>>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Some(p) = &self.progress {
            p.bytes_read.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
}

fn is_gzip_file(path: &Path) -> io::Result<bool> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
    {
        return Ok(true);
    }
    let mut f = File::open(path)?;
    let mut magic = [0u8; 2];
    let n = f.read(&mut magic)?;
    Ok(n == 2 && magic == [0x1f, 0x8b])
}

/// Incrementally yields SQL statements from a [`BufRead`] without loading the
/// whole file into memory.
pub struct StreamingSqlReader<R: BufRead> {
    reader: R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    in_single: bool,
    in_double: bool,
    in_line_comment: bool,
    block_depth: usize,
    dollar_tag: Option<String>,
    backslash_escapes: bool,
}

impl<R: BufRead> StreamingSqlReader<R> {
    /// A reader for standard SQL strings, where a backslash is an ordinary
    /// character (PostgreSQL, SQLite).
    pub fn new(reader: R) -> Self {
        Self::with_backslash_escapes(reader, false)
    }

    /// `backslash_escapes`: treat `\` inside single-quoted strings as an
    /// escape character (MySQL's default).
    pub fn with_backslash_escapes(reader: R, backslash_escapes: bool) -> Self {
        Self {
            reader,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            in_single: false,
            in_double: false,
            in_line_comment: false,
            block_depth: 0,
            dollar_tag: None,
            backslash_escapes,
        }
    }

    fn fill_more(&mut self) -> io::Result<bool> {
        if self.eof {
            return Ok(false);
        }
        let mut line = Vec::new();
        let n = self.reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            self.eof = true;
            return Ok(false);
        }
        self.buf.extend_from_slice(&line);
        Ok(true)
    }

    pub fn next_statement(&mut self) -> io::Result<Option<String>> {
        loop {
            while self.pos < self.buf.len() {
                let b = self.buf[self.pos];
                let rest = &self.buf[self.pos..];

                if self.in_line_comment {
                    self.pos += 1;
                    if b == b'\n' {
                        self.in_line_comment = false;
                    }
                    continue;
                }

                if self.block_depth > 0 {
                    if rest.starts_with(b"/*") {
                        self.block_depth += 1;
                        self.pos += 2;
                        continue;
                    }
                    if rest.starts_with(b"*/") {
                        self.block_depth -= 1;
                        self.pos += 2;
                        continue;
                    }
                    self.pos += 1;
                    continue;
                }

                if let Some(tag) = &self.dollar_tag {
                    if rest.starts_with(tag.as_bytes()) {
                        self.pos += tag.len();
                        self.dollar_tag = None;
                        continue;
                    }
                    self.pos += 1;
                    continue;
                }

                if self.in_single {
                    if self.backslash_escapes && b == b'\\' && self.pos + 1 < self.buf.len() {
                        self.pos += 2;
                        continue;
                    }
                    if b == b'\'' {
                        if self.pos + 1 < self.buf.len() && self.buf[self.pos + 1] == b'\'' {
                            self.pos += 2;
                            continue;
                        }
                        if self.pos + 1 == self.buf.len() && !self.eof {
                            if !self.fill_more()? {
                                self.in_single = false;
                                self.pos += 1;
                            }
                            continue;
                        }
                        self.in_single = false;
                    }
                    self.pos += 1;
                    continue;
                }

                if self.in_double {
                    if b == b'"' {
                        if self.pos + 1 < self.buf.len() && self.buf[self.pos + 1] == b'"' {
                            self.pos += 2;
                            continue;
                        }
                        self.in_double = false;
                    }
                    self.pos += 1;
                    continue;
                }

                if rest.starts_with(b"--") {
                    self.in_line_comment = true;
                    self.pos += 2;
                    continue;
                }
                if rest.starts_with(b"/*") {
                    self.block_depth = 1;
                    self.pos += 2;
                    continue;
                }
                if b == b'\'' {
                    self.in_single = true;
                    self.pos += 1;
                    continue;
                }
                if b == b'"' {
                    self.in_double = true;
                    self.pos += 1;
                    continue;
                }
                if b == b'$'
                    && !self.backslash_escapes
                    && !self.pos.checked_sub(1).is_some_and(|i| {
                        let p = self.buf[i];
                        p.is_ascii_alphanumeric() || p == b'_' || p == b'$'
                    })
                    && let Some(tag) = parse_dollar_tag(rest)
                {
                    self.pos += tag.len();
                    self.dollar_tag = Some(tag);
                    continue;
                }
                if b == b';' {
                    let stmt_bytes = self.buf[..self.pos].to_vec();
                    self.buf.drain(..=self.pos);
                    self.pos = 0;
                    let stmt = String::from_utf8_lossy(&stmt_bytes).trim().to_owned();
                    if !is_effectively_empty(&stmt) {
                        return Ok(Some(stmt));
                    }
                    continue;
                }
                self.pos += 1;
            }

            if !self.fill_more()? {
                if self.buf.is_empty() {
                    return Ok(None);
                }
                let tail = std::mem::take(&mut self.buf);
                self.pos = 0;
                let stmt = String::from_utf8_lossy(&tail).trim().to_owned();
                if is_effectively_empty(&stmt) {
                    return Ok(None);
                }
                return Ok(Some(stmt));
            }
        }
    }
}

fn parse_dollar_tag(bytes: &[u8]) -> Option<String> {
    if bytes.first() != Some(&b'$') {
        return None;
    }
    let mut i = 1;
    while i < bytes.len() && i <= 64 {
        let c = bytes[i];
        if c == b'$' {
            return std::str::from_utf8(&bytes[..=i]).ok().map(str::to_owned);
        }
        if !(c.is_ascii_alphanumeric() || c == b'_') {
            return None;
        }
        i += 1;
    }
    None
}

fn is_effectively_empty(stmt: &str) -> bool {
    let mut s = stmt.trim();
    loop {
        if s.starts_with("--") {
            match s.find('\n') {
                Some(nl) => s = s[nl + 1..].trim(),
                None => return true,
            }
        } else if s.starts_with("/*") {
            match s.find("*/") {
                Some(end) => s = s[end + 2..].trim(),
                None => return true,
            }
        } else {
            return s.is_empty();
        }
    }
}

async fn exec_one(conn: &dyn Connection, sql: &str) -> Result<()> {
    let mut stream = conn.execute(sql, 10).await?;
    while let Some(ev) = stream.next().await {
        ev?;
    }
    Ok(())
}

/// Restore a `.sql` or `.sql.gz` file into `conn` by streaming statements.
pub async fn restore_sql_file(
    conn: Arc<dyn Connection>,
    path: impl AsRef<Path>,
    options: &RestoreOptions,
    progress: Option<&Arc<RestoreProgress>>,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<RestoreStats> {
    let path = path.as_ref();
    let total_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if let Some(p) = progress {
        p.total_bytes.store(total_bytes, Ordering::Relaxed);
    }

    let gzip = is_gzip_file(path).map_err(io_err)?;
    let file = CountingReader {
        inner: File::open(path).map_err(io_err)?,
        progress: progress.cloned(),
    };
    let input: Box<dyn BufRead + Send> = if gzip {
        Box::new(BufReader::with_capacity(256 * 1024, GzDecoder::new(file)))
    } else {
        Box::new(BufReader::with_capacity(256 * 1024, file))
    };
    let backslash = conn.kind() == DriverKind::MySql;
    let mut reader = StreamingSqlReader::with_backslash_escapes(input, backslash);

    if options.transactional {
        exec_one(&*conn, conn.begin_statement()).await?;
    }
    // In PostgreSQL one failed statement aborts the whole transaction, so
    // "continue on error" inside a transaction needs a savepoint per statement.
    let savepoints = options.transactional && !options.stop_on_error;

    let mut stats = RestoreStats::default();
    let mut idx = 0u64;

    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            if options.transactional {
                let _ = exec_one(&*conn, "ROLLBACK").await;
            }
            return Err(Error::Cancelled);
        }

        let Some(stmt) = reader.next_statement().map_err(io_err)? else {
            break;
        };
        idx += 1;
        stats.bytes_read += stmt.len() as u64 + 1;

        if savepoints {
            exec_one(&*conn, "SAVEPOINT rowlens_restore").await?;
        }
        let result = exec_one(&*conn, &stmt).await;
        if savepoints {
            let end = if result.is_ok() {
                "RELEASE SAVEPOINT rowlens_restore"
            } else {
                "ROLLBACK TO SAVEPOINT rowlens_restore"
            };
            exec_one(&*conn, end).await?;
        }
        match result {
            Ok(()) => {
                stats.statements_executed += 1;
                if let Some(p) = progress {
                    p.statements_done.fetch_add(1, Ordering::Relaxed);
                }
            }
            Err(e) => {
                if options.stop_on_error {
                    if options.transactional {
                        let _ = exec_one(&*conn, "ROLLBACK").await;
                    }
                    return Err(e);
                }
                stats.failed_statements.push((idx, e.to_string()));
                if let Some(p) = progress {
                    p.errors.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }

    if options.transactional {
        exec_one(&*conn, "COMMIT").await?;
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use futures::StreamExt;
    use rowlens_core::{ConnectionConfig, DriverKind, QueryEvent};
    use std::io::Write;

    #[test]
    fn streaming_reader_handles_quotes_comments_and_dollar_bodies() {
        let sql = "\
            -- header comment\n\
            CREATE TABLE t (id INT, note TEXT);\n\
            /* block ; comment */\n\
            INSERT INTO t VALUES (1, 'a;b''c'), (2, 'line1\nline2');\n\
            CREATE FUNCTION f() RETURNS int AS $$ BEGIN RETURN 1; END; $$ LANGUAGE plpgsql;\n";
        let mut r = StreamingSqlReader::new(io::Cursor::new(sql.as_bytes()));
        let s1 = r.next_statement().unwrap().unwrap();
        assert!(s1.ends_with("CREATE TABLE t (id INT, note TEXT)"));
        let s2 = r.next_statement().unwrap().unwrap();
        assert!(s2.contains("INSERT INTO t VALUES"));
        assert!(s2.contains("'a;b''c'"));
        let s3 = r.next_statement().unwrap().unwrap();
        assert!(s3.contains("$$ BEGIN RETURN 1; END; $$"));
        assert!(r.next_statement().unwrap().is_none());
    }

    #[test]
    fn backslash_is_literal_unless_mysql() {
        let sql = "INSERT INTO t VALUES ('C:\\dir\\'); INSERT INTO t VALUES ('x');";
        let mut r = StreamingSqlReader::new(io::Cursor::new(sql.as_bytes()));
        assert_eq!(
            r.next_statement().unwrap().unwrap(),
            "INSERT INTO t VALUES ('C:\\dir\\')"
        );
        assert_eq!(
            r.next_statement().unwrap().unwrap(),
            "INSERT INTO t VALUES ('x')"
        );

        let sql = "INSERT INTO t VALUES ('it\\'s; ok'); SELECT 1;";
        let mut r =
            StreamingSqlReader::with_backslash_escapes(io::Cursor::new(sql.as_bytes()), true);
        assert_eq!(
            r.next_statement().unwrap().unwrap(),
            "INSERT INTO t VALUES ('it\\'s; ok')"
        );
        assert_eq!(r.next_statement().unwrap().unwrap(), "SELECT 1");
    }

    #[test]
    fn dollar_inside_identifier_is_not_a_quote() {
        let sql = "SELECT a$b$ FROM t; SELECT 2;";
        let mut r = StreamingSqlReader::new(io::Cursor::new(sql.as_bytes()));
        assert_eq!(r.next_statement().unwrap().unwrap(), "SELECT a$b$ FROM t");
        assert_eq!(r.next_statement().unwrap().unwrap(), "SELECT 2");
    }

    #[tokio::test]
    async fn sqlite_restore_plain_and_gzip_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("target.sqlite");
        let mut cfg = ConnectionConfig::new(DriverKind::Sqlite);
        cfg.database = Some(db_path.to_string_lossy().into_owned());
        let conn = rowlens_drivers::driver_for(DriverKind::Sqlite)
            .unwrap()
            .connect(&cfg)
            .await
            .unwrap();

        let sql_gz = dir.path().join("backup.sql.gz");
        {
            let f = File::create(&sql_gz).unwrap();
            let mut gz = GzEncoder::new(f, Compression::fast());
            gz.write_all(
                b"-- dump\nCREATE TABLE items (id INT PRIMARY KEY, name TEXT);\nINSERT INTO items VALUES (1, 'one'), (2, 'two;three');\n",
            )
            .unwrap();
            gz.finish().unwrap();
        }

        let progress = Arc::new(RestoreProgress::default());
        let stats = restore_sql_file(
            conn.clone(),
            &sql_gz,
            &RestoreOptions::default(),
            Some(&progress),
            None,
        )
        .await
        .unwrap();

        assert_eq!(stats.statements_executed, 2);
        assert!(stats.failed_statements.is_empty());

        let mut stream = conn
            .execute("SELECT COUNT(*) FROM items", 10)
            .await
            .unwrap();
        let mut count = None;
        while let Some(ev) = stream.next().await {
            if let QueryEvent::Rows(rows) = ev.unwrap() {
                count = Some(rows[0][0].clone());
            }
        }
        assert_eq!(count, Some(rowlens_core::Value::Int(2)));
    }
}
