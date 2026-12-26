//! Streaming SQL file restore (`.sql` and `.sql.gz`).
//!
//! Reads statements incrementally from a [`BufRead`] stream so a multi-gigabyte
//! dump never has to fit in memory at once. Understands what the usual tools
//! write for each database: strings and quoted names of the dialect, comments
//! (MySQL's `/*! ... */` are statements), routine bodies, `DELIMITER` lines
//! (mysqldump), `$$...$$` bodies and `COPY ... FROM stdin` data (pg_dump, which
//! is turned into `INSERT`s), and `GO` batches (SQL Server).

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use flate2::read::GzDecoder;
use futures::StreamExt;
use rowlens_core::{
    Connection, DriverKind, Error, QueryError, QueryEvent, Result, Savepoint, Value,
};
use rowlens_sql::{BodyTracker, Dialect};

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

/// Most rows, and most bytes of values, in one `INSERT` made from `COPY` data.
const COPY_ROWS: usize = 500;
const COPY_BYTES: usize = 1024 * 1024;

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Incrementally yields SQL statements from a [`BufRead`] without loading the
/// whole file into memory.
pub struct StreamingSqlReader<R: BufRead> {
    reader: R,
    dialect: Dialect,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    /// The first line was read.
    started: bool,
    /// Closing quote of the string or quoted name being read, and whether a
    /// backslash escapes in it.
    quote: Option<(u8, bool)>,
    in_line_comment: bool,
    block_depth: usize,
    dollar_tag: Option<String>,
    /// What ends a statement (`DELIMITER` changes it).
    delimiter: Vec<u8>,
    state: State,
    /// `INSERT` head for the `COPY` data being read.
    copy: Option<String>,
}

/// The statement being collected.
#[derive(Default)]
struct State {
    has_code: bool,
    body: BodyTracker,
    /// T-SQL: open `BEGIN ... END` blocks and `CASE`s.
    blocks: u32,
    /// T-SQL: the statement goes on to the end of its batch (a routine body,
    /// or variables, which live as long as the batch).
    whole_batch: bool,
    /// The previous word, when nothing came after it.
    last_word: String,
}

impl State {
    fn word(&mut self, word: &str, dialect: Dialect) {
        self.has_code = true;
        self.body.word(word);
        let word = word.to_ascii_uppercase();
        if dialect == Dialect::SqlServer {
            match word.as_str() {
                "BEGIN" | "CASE" => self.blocks += 1,
                "END" => self.blocks = self.blocks.saturating_sub(1),
                // `BEGIN TRANSACTION` opens no block.
                "TRAN" | "TRANSACTION" | "DISTRIBUTED" if self.last_word == "BEGIN" => {
                    self.blocks = self.blocks.saturating_sub(1);
                }
                _ => {}
            }
            let leading = self.body.leading();
            let routine = matches!(word.as_str(), "PROC" | "PROCEDURE" | "FUNCTION" | "TRIGGER")
                && leading.len() <= 4
                && matches!(leading[0].as_str(), "CREATE" | "ALTER");
            if routine || (leading.len() == 1 && word == "DECLARE") {
                self.whole_batch = true;
            }
        }
        self.last_word = word;
    }

    fn other(&mut self) {
        self.has_code = true;
        self.body.other();
        self.last_word.clear();
    }

    /// Whether a `;` here is inside the statement.
    fn is_open(&self) -> bool {
        self.whole_batch || self.blocks > 0 || self.body.in_body()
    }
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

impl<R: BufRead> StreamingSqlReader<R> {
    /// A reader for standard SQL strings, where a backslash is an ordinary
    /// character (PostgreSQL).
    pub fn new(reader: R) -> Self {
        Self::for_dialect(reader, Dialect::Postgres)
    }

    /// `backslash_escapes`: read a MySQL script, where `\` inside a string is
    /// an escape character.
    pub fn with_backslash_escapes(reader: R, backslash_escapes: bool) -> Self {
        let dialect = if backslash_escapes {
            Dialect::MySql
        } else {
            Dialect::Postgres
        };
        Self::for_dialect(reader, dialect)
    }

    /// A reader for a script written for `dialect`.
    pub fn for_dialect(reader: R, dialect: Dialect) -> Self {
        Self {
            reader,
            dialect,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            started: false,
            quote: None,
            in_line_comment: false,
            block_depth: 0,
            dollar_tag: None,
            delimiter: b";".to_vec(),
            state: State::default(),
            copy: None,
        }
    }

    /// Read one more line into the buffer.
    fn fill_more(&mut self) -> io::Result<bool> {
        if self.eof {
            return Ok(false);
        }
        if self.reader.read_until(b'\n', &mut self.buf)? == 0 {
            self.eof = true;
            return Ok(false);
        }
        if !std::mem::replace(&mut self.started, true) && self.buf.starts_with(b"\xef\xbb\xbf") {
            self.buf.drain(..3); // byte order mark
        }
        Ok(true)
    }

    /// End of the line holding `pos` (its `\n`, or the end of the buffer:
    /// whole lines are read).
    fn line_end(&self) -> usize {
        self.buf[self.pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(self.buf.len(), |i| self.pos + i)
    }

    /// Whether only blanks come before `pos` on its line.
    fn at_line_start(&self) -> bool {
        self.buf[..self.pos]
            .iter()
            .rev()
            .take_while(|&&b| b != b'\n')
            .all(u8::is_ascii_whitespace)
    }

    /// Take the text up to `pos` as a statement (`None` when it is only
    /// comments) and go on after `skip` more bytes.
    fn take(&mut self, skip: usize) -> io::Result<Option<String>> {
        let statement = if self.state.has_code {
            decode(&self.buf[..self.pos], self.dialect)?
                .trim()
                .to_owned()
        } else {
            String::new()
        };
        self.buf.drain(..(self.pos + skip).min(self.buf.len()));
        self.pos = 0;
        let state = std::mem::take(&mut self.state);
        Ok(state.has_code.then_some(statement))
    }

    pub fn next_statement(&mut self) -> io::Result<Option<String>> {
        if self.copy.is_some()
            && let Some(insert) = self.next_copy_insert()?
        {
            return Ok(Some(insert));
        }
        loop {
            while self.pos < self.buf.len() {
                let Some(statement) = self.step()? else {
                    continue;
                };
                if self.dialect == Dialect::Postgres
                    && let Some(head) = copy_from_stdin(&statement)?
                {
                    // The data starts on the next line.
                    let rest = self.line_end();
                    self.buf.drain(..(rest + 1).min(self.buf.len()));
                    self.copy = Some(head);
                    if let Some(insert) = self.next_copy_insert()? {
                        return Ok(Some(insert));
                    }
                    continue;
                }
                return Ok(Some(statement));
            }

            if !self.fill_more()? {
                self.pos = self.buf.len();
                return self.take(0);
            }
        }
    }

    /// Read one piece of the buffer at `pos`. Returns a statement when the
    /// piece ends one.
    fn step(&mut self) -> io::Result<Option<String>> {
        let b = self.buf[self.pos];
        let rest = &self.buf[self.pos..];
        let mysql = self.dialect == Dialect::MySql;
        let sql_server = self.dialect == Dialect::SqlServer;

        if self.in_line_comment {
            self.pos = self.line_end();
            self.in_line_comment = false;
            return Ok(None);
        }
        if self.block_depth > 0 {
            // Only these two nest comments.
            let nested = matches!(self.dialect, Dialect::Postgres | Dialect::SqlServer);
            if rest.starts_with(b"*/") {
                self.block_depth -= 1;
                self.pos += 2;
            } else if nested && rest.starts_with(b"/*") {
                self.block_depth += 1;
                self.pos += 2;
            } else {
                self.pos += 1;
            }
            return Ok(None);
        }
        if let Some(tag) = &self.dollar_tag {
            if rest.starts_with(tag.as_bytes()) {
                self.pos += tag.len();
                self.dollar_tag = None;
            } else {
                self.pos += 1;
            }
            return Ok(None);
        }
        if let Some((close, escapes)) = self.quote {
            if (escapes && b == b'\\') || (b == close && rest.get(1) == Some(&close)) {
                // Lines are read whole, so the next byte is only missing at
                // the end of the file.
                self.pos = (self.pos + 2).min(self.buf.len());
            } else {
                self.pos += 1;
                if b == close {
                    self.quote = None;
                }
            }
            return Ok(None);
        }

        if b.is_ascii_whitespace() {
            self.pos += 1;
            return Ok(None);
        }
        if rest.starts_with(&self.delimiter) && (self.delimiter != b";" || !self.state.is_open()) {
            return self.take(self.delimiter.len());
        }
        // MySQL's `--` needs a blank after it (`5--3` is a subtraction).
        let dashes = rest.starts_with(b"--")
            && (!mysql || rest.get(2).is_none_or(|c| c.is_ascii_whitespace()));
        if dashes || (mysql && b == b'#') {
            self.in_line_comment = true;
            return Ok(None);
        }
        if rest.starts_with(b"/*") {
            // `/*!40101 SET ... */`: MySQL runs what is inside.
            if mysql && (rest.starts_with(b"/*!") || rest.starts_with(b"/*M!")) {
                self.state.has_code = true;
            }
            self.block_depth = 1;
            self.pos += 2;
            return Ok(None);
        }
        if self.dialect == Dialect::Postgres
            && b == b'\\'
            && !self.state.has_code
            && self.at_line_start()
        {
            // psql commands. pg_dump writes `\restrict`; the others that
            // only change how psql prints can be left out too.
            let end = self.line_end();
            let line = String::from_utf8_lossy(&self.buf[self.pos..end]).into_owned();
            let command = line.split_whitespace().next().unwrap_or_default();
            if matches!(
                command,
                "\\c"
                    | "\\connect"
                    | "\\i"
                    | "\\ir"
                    | "\\include"
                    | "\\include_relative"
                    | "\\copy"
            ) {
                return Err(invalid(format!(
                    "the psql command {command} cannot be run here; use psql for this file"
                )));
            }
            self.buf.drain(self.pos..end);
            return Ok(None);
        }
        if matches!(b, b'\'' | b'"' | b'`' | b'[') {
            let e_string = self.dialect == Dialect::Postgres
                && self.state.last_word == "E"
                && self.pos > 0
                && self.buf[self.pos - 1].eq_ignore_ascii_case(&b'e');
            self.quote = match b {
                b'\'' => Some((b, mysql || e_string)),
                b'"' => Some((b, mysql)),
                b'`' if self.dialect != Dialect::Postgres => Some((b, false)),
                b'[' if sql_server || self.dialect == Dialect::Sqlite => Some((b']', false)),
                _ => None,
            };
            self.state.other();
            self.pos += 1;
            return Ok(None);
        }
        if b == b'$'
            && self.dialect == Dialect::Postgres
            && let Some(tag) = parse_dollar_tag(rest)
        {
            self.pos += tag.len();
            self.dollar_tag = Some(tag);
            self.state.other();
            return Ok(None);
        }
        if is_word_byte(b) {
            let mut len = 1;
            while rest.get(len).is_some_and(|&c| is_word_byte(c))
                // `END$$`: a delimiter may be glued to a word.
                && !(self.delimiter != b";" && rest[len..].starts_with(&self.delimiter))
            {
                len += 1;
            }
            let word = String::from_utf8_lossy(&rest[..len]).into_owned();
            let line_end = self.line_end();
            let after = String::from_utf8_lossy(&self.buf[self.pos + len..line_end]).into_owned();

            // Client commands: they are not for the server.
            if mysql && !self.state.has_code && word.eq_ignore_ascii_case("DELIMITER") {
                let new = after.trim();
                if !new.is_empty() {
                    self.delimiter = new.as_bytes().to_vec();
                }
                self.buf.drain(self.pos..line_end);
                return Ok(None);
            }
            if sql_server && word.eq_ignore_ascii_case("GO") && self.at_line_start() {
                let count = after.split("--").next().unwrap_or_default().trim();
                if count.bytes().all(|c| c.is_ascii_digit()) {
                    return self.take(line_end - self.pos);
                }
            }
            self.state.word(&word, self.dialect);
            self.pos += len;
            return Ok(None);
        }
        self.state.other();
        self.pos += 1;
        Ok(None)
    }

    /// The next rows of the `COPY` data as an `INSERT`; `None` after the last.
    fn next_copy_insert(&mut self) -> io::Result<Option<String>> {
        let Some(head) = self.copy.clone() else {
            return Ok(None);
        };
        let mut sql = String::new();
        let mut rows = 0;
        while rows < COPY_ROWS && sql.len() < COPY_BYTES {
            self.pos = 0;
            if self.buf.is_empty() && !self.fill_more()? {
                return Err(invalid(
                    "the file ends inside COPY data (no \\. line)".into(),
                ));
            }
            let end = self.line_end();
            let line = decode(&self.buf[..end], self.dialect)?;
            self.buf.drain(..(end + 1).min(self.buf.len()));
            let line = line.strip_suffix('\r').unwrap_or(&line);
            if line == "\\." {
                self.copy = None;
                break;
            }
            sql.push_str(if rows == 0 { &head } else { ",\n" });
            sql.push('(');
            for (i, field) in line.split('\t').enumerate() {
                if i > 0 {
                    sql.push_str(", ");
                }
                match copy_field(field) {
                    None => sql.push_str("NULL"),
                    Some(text) => {
                        // The same whatever `standard_conforming_strings` is.
                        sql.push_str(if text.contains('\\') { "E'" } else { "'" });
                        sql.push_str(&text.replace('\\', "\\\\").replace('\'', "''"));
                        sql.push('\'');
                    }
                }
            }
            sql.push(')');
            rows += 1;
        }
        Ok((rows > 0).then_some(sql))
    }
}

/// The text of a statement. mysqldump writes binary values raw, as
/// `_binary '...'`; those that are not text become `0x...`. Nothing is ever
/// replaced by something close to it.
fn decode(bytes: &[u8], dialect: Dialect) -> io::Result<String> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_owned());
    }
    let not_utf8 = || invalid("the file is not UTF-8 text; save it as UTF-8 first".into());
    if dialect != Dialect::MySql {
        return Err(not_utf8());
    }
    const PREFIX: &[u8] = b"_binary ";
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let quote = bytes[i];
        if !matches!(quote, b'\'' | b'"' | b'`') {
            out.push(quote);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        let mut value = Vec::new();
        while i < bytes.len() {
            match (bytes[i], bytes.get(i + 1)) {
                (b'\\', Some(&c)) if quote != b'`' => {
                    value.push(match c {
                        b'0' => 0,
                        b'b' => 8,
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        b'Z' => 26,
                        c => c,
                    });
                    i += 2;
                }
                (c, Some(&next)) if c == quote && next == quote => {
                    value.push(quote);
                    i += 2;
                }
                (c, _) => {
                    i += 1;
                    if c == quote {
                        break;
                    }
                    value.push(c);
                }
            }
        }
        if quote != b'`' && out.ends_with(PREFIX) && std::str::from_utf8(&value).is_err() {
            out.truncate(out.len() - PREFIX.len());
            out.extend_from_slice(b"0x");
            for b in &value {
                out.extend_from_slice(format!("{b:02x}").as_bytes());
            }
        } else {
            out.extend_from_slice(&bytes[start..i]);
        }
    }
    String::from_utf8(out).map_err(|_| not_utf8())
}

/// For `COPY t (a, b) FROM stdin`, the head of the `INSERT` that does the same.
fn copy_from_stdin(statement: &str) -> io::Result<Option<String>> {
    let tokens: Vec<_> = rowlens_sql::Lexer::new(statement, Dialect::Postgres)
        .filter(|t| !t.is_trivia())
        .collect();
    let is = |i: usize, word: &str| {
        tokens
            .get(i)
            .is_some_and(|t| t.text(statement).eq_ignore_ascii_case(word))
    };
    if !is(0, "COPY") {
        return Ok(None);
    }
    let Some(from) = (1..tokens.len()).find(|&i| is(i, "FROM") && is(i + 1, "STDIN")) else {
        return Ok(None);
    };
    let target = statement[tokens[0].range.end..tokens[from].range.start].trim();
    if tokens.len() > from + 2 {
        return Err(invalid(format!(
            "COPY {target} FROM stdin has options, and only the plain text format can be \
             restored here; use psql for this file"
        )));
    }
    // A dump gives the values of GENERATED ALWAYS columns too.
    Ok(Some(format!(
        "INSERT INTO {target} OVERRIDING SYSTEM VALUE VALUES\n"
    )))
}

/// Decode one field of `COPY`'s text format; `None` is NULL.
fn copy_field(field: &str) -> Option<String> {
    if field == "\\N" {
        return None;
    }
    if !field.contains('\\') {
        return Some(field.to_owned());
    }
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' || i + 1 == bytes.len() {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 2;
        // Up to `max` digits of `radix`, from `start`.
        let number = |start: usize, max: usize, radix: u32| {
            let digits = bytes[start..]
                .iter()
                .take(max)
                .take_while(|b| (**b as char).is_digit(radix))
                .count();
            let text = std::str::from_utf8(&bytes[start..start + digits]).unwrap_or_default();
            (u32::from_str_radix(text, radix).unwrap_or(0) as u8, digits)
        };
        match bytes[i - 1] {
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(11),
            b'0'..=b'7' => {
                let (value, digits) = number(i - 1, 3, 8);
                out.push(value);
                i += digits - 1;
            }
            b'x' if bytes.get(i).is_some_and(u8::is_ascii_hexdigit) => {
                let (value, digits) = number(i, 2, 16);
                out.push(value);
                i += digits;
            }
            c => out.push(c),
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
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

async fn exec_one(conn: &dyn Connection, sql: &str) -> Result<()> {
    let mut stream = conn.execute(sql, 10).await?;
    while let Some(ev) = stream.next().await {
        ev?;
    }
    Ok(())
}

/// Whether a SQL Server session has a transaction open.
async fn in_transaction(conn: &dyn Connection) -> Result<bool> {
    let mut stream = conn.execute("SELECT @@TRANCOUNT", 1).await?;
    let mut open = false;
    while let Some(event) = stream.next().await {
        if let QueryEvent::Rows(rows) = event? {
            open |= matches!(rows.first().and_then(|r| r.first()), Some(Value::Int(n)) if *n > 0);
        }
    }
    Ok(open)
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
    let dialect = match conn.kind() {
        DriverKind::Postgres => Dialect::Postgres,
        DriverKind::MySql => Dialect::MySql,
        DriverKind::Sqlite => Dialect::Sqlite,
        DriverKind::SqlServer => Dialect::SqlServer,
        kind @ (DriverKind::MongoDb | DriverKind::Redis) => {
            return Err(Error::Unsupported(format!(
                "a SQL file cannot be restored into {kind}"
            )));
        }
    };
    let mut reader = StreamingSqlReader::for_dialect(input, dialect);

    if options.transactional {
        exec_one(&*conn, conn.begin_statement()).await?;
    }
    // In PostgreSQL one failed statement aborts the whole transaction, so
    // "continue on error" inside a transaction needs a savepoint per statement.
    let savepoint = (options.transactional && !options.stop_on_error)
        .then(|| Savepoint::new(conn.kind(), "rowlens_restore"));

    let mut stats = RestoreStats::default();
    let mut idx = 0u64;

    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            if options.transactional {
                let _ = exec_one(&*conn, "ROLLBACK").await;
            }
            return Err(Error::Cancelled);
        }

        let stmt = match reader.next_statement() {
            Ok(Some(stmt)) => stmt,
            Ok(None) => break,
            Err(e) => {
                if options.transactional {
                    let _ = exec_one(&*conn, "ROLLBACK").await;
                }
                return Err(io_err(e));
            }
        };
        idx += 1;
        stats.bytes_read += stmt.len() as u64 + 1;

        if let Some(savepoint) = &savepoint {
            exec_one(&*conn, &savepoint.begin).await?;
        }
        let result = exec_one(&*conn, &stmt).await;
        if let Some(savepoint) = &savepoint {
            if let Err(e) = &result {
                // Some errors end the whole transaction in SQL Server: what
                // came before is gone, so going on would restore only a part.
                if conn.kind() == DriverKind::SqlServer && !in_transaction(&*conn).await? {
                    return Err(io_err(format!(
                        "SQL Server ended the transaction at statement {idx}, and nothing was \
                         restored: {e}"
                    )));
                }
                exec_one(&*conn, &savepoint.rollback).await?;
            }
            if let Some(release) = &savepoint.release {
                exec_one(&*conn, release).await?;
            }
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
    use rowlens_core::{ConnectionConfig, DriverKind};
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

    fn all(sql: &str, dialect: Dialect) -> Vec<String> {
        let mut r = StreamingSqlReader::for_dialect(io::Cursor::new(sql.as_bytes()), dialect);
        let mut out = Vec::new();
        while let Some(s) = r.next_statement().unwrap() {
            out.push(s);
        }
        out
    }

    #[test]
    fn mysqldump_files() {
        let sql = "/*!40101 SET NAMES utf8mb4 */;\n\
            # a comment; with a semicolon and it's quote\n\
            INSERT INTO `a;b` VALUES (\"x\\\";y\", 5--3);\n\
            DELIMITER ;;\n\
            /*!50003 CREATE*/ /*!50003 TRIGGER t BEFORE INSERT ON a FOR EACH ROW BEGIN\n\
            SET NEW.x = 1; SET NEW.y = 2;\nEND */;;\n\
            DELIMITER ;\n\
            CREATE PROCEDURE p() BEGIN SELECT 1; IF a THEN SELECT 2; END IF; END;\n\
            -- done\n\
            SELECT 3;\n";
        let s = all(sql, Dialect::MySql);
        assert_eq!(s.len(), 5, "{s:#?}");
        assert_eq!(s[0], "/*!40101 SET NAMES utf8mb4 */");
        assert!(s[1].ends_with("(\"x\\\";y\", 5--3)"), "{}", s[1]);
        assert!(s[2].ends_with("SET NEW.y = 2;\nEND */"), "{}", s[2]);
        assert!(s[3].ends_with("END IF; END"), "{}", s[3]);
        assert_eq!(
            all(
                "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\n",
                Dialect::MySql
            ),
            ["CREATE PROCEDURE p() BEGIN SELECT 1; END"]
        );
    }

    #[test]
    fn raw_binary_values_survive() {
        let file = b"\xef\xbb\xbfINSERT INTO t VALUES (_binary '\\0\xff\\'\xfe','x _binary \\'y');";
        let mut r = StreamingSqlReader::for_dialect(io::Cursor::new(&file[..]), Dialect::MySql);
        assert_eq!(
            r.next_statement().unwrap().unwrap(),
            "INSERT INTO t VALUES (0x00ff27fe,'x _binary \\'y')"
        );
        for dialect in [Dialect::MySql, Dialect::Postgres] {
            let mut r = StreamingSqlReader::for_dialect(
                io::Cursor::new(&b"INSERT INTO t VALUES ('\xe9');"[..]),
                dialect,
            );
            assert!(r.next_statement().is_err());
        }
    }

    #[test]
    fn pg_dump_files() {
        let sql = "\\restrict abc\n\
            SELECT pg_catalog.set_config('search_path', '', false);\n\
            COPY public.\"T\" (id, \"from\", b) FROM stdin;\n\
            1\tit's; ok\t\\\\x00ff\n\
            2\t\\N\ta\\tb\\nc\n\
            \\.\n\n\
            COPY public.empty (id) FROM stdin;\n\\.\n\
            SELECT E'it\\'s;', 2;\n\\unrestrict abc\n";
        let s = all(sql, Dialect::Postgres);
        assert_eq!(s.len(), 3, "{s:#?}");
        assert_eq!(
            s[1],
            "INSERT INTO public.\"T\" (id, \"from\", b) OVERRIDING SYSTEM VALUE VALUES\n\
             ('1', 'it''s; ok', E'\\\\x00ff'),\n('2', NULL, 'a\tb\nc')"
        );
        assert_eq!(s[2], "SELECT E'it\\'s;', 2");

        let many: String = (0..1200).map(|i| format!("{i}\n")).collect();
        let s = all(
            &format!("COPY t (id) FROM stdin;\n{many}\\.\n"),
            Dialect::Postgres,
        );
        assert_eq!(s.len(), 3);

        for bad in [
            "COPY t FROM stdin WITH (FORMAT csv);\n1\n\\.\n",
            "COPY t (id) FROM stdin;\n1\n",
            "\\connect other\n",
        ] {
            let mut r = StreamingSqlReader::new(io::Cursor::new(bad.as_bytes()));
            let mut last = r.next_statement();
            while let Ok(Some(_)) = last {
                last = r.next_statement();
            }
            assert!(last.is_err(), "{bad}");
        }
    }

    #[test]
    fn sql_server_batches() {
        let sql = "CREATE TABLE [a;]]b] (x int);\nINSERT INTO t VALUES (N'GO');\nGO\n\
            CREATE OR ALTER PROCEDURE p AS\nSELECT 1; SELECT 2;\nGO 1\n\
            DECLARE @x int = 1;\nSELECT @x;\ngo -- end\n\
            BEGIN TRANSACTION;\nIF 1 = 1 BEGIN SELECT 1; SELECT CASE WHEN 1 = 1 THEN 2 END; END;\n\
            COMMIT;\n";
        let s = all(sql, Dialect::SqlServer);
        assert_eq!(
            s,
            [
                "CREATE TABLE [a;]]b] (x int)",
                "INSERT INTO t VALUES (N'GO')",
                "CREATE OR ALTER PROCEDURE p AS\nSELECT 1; SELECT 2;",
                "DECLARE @x int = 1;\nSELECT @x;",
                "BEGIN TRANSACTION",
                "IF 1 = 1 BEGIN SELECT 1; SELECT CASE WHEN 1 = 1 THEN 2 END; END",
                "COMMIT",
            ]
        );
    }

    #[test]
    fn sqlite_triggers_stay_whole() {
        let sql = "CREATE TRIGGER t AFTER INSERT ON a BEGIN UPDATE b SET x = 1; DELETE FROM c; END;\n\
            SELECT 1;";
        assert_eq!(all(sql, Dialect::Sqlite).len(), 2);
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
