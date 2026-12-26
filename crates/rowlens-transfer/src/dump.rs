//! High-throughput table and schema dump pipeline.
//!
//! Uses server-side `COPY ... TO STDOUT` when the driver supports it
//! (PostgreSQL), bypassing per-row [`rowlens_core::Value`] decoding for
//! maximum throughput. Falls back to high-batch [`DriverSource`] streaming
//! into [`ExportSink`] for other drivers or formats, and runs independent
//! tables concurrently up to `jobs` workers.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use flate2::Compression;
use flate2::write::GzEncoder;
use futures::StreamExt;
use futures::future::BoxFuture;
use rowlens_core::{Connection, DriverKind, Error, QueryError, Result};
use rowlens_export::{Format, Options as ExportOptions};

use async_trait::async_trait;
use rowlens_core::{Column, Row};

use crate::{DriverSource, ExportSink, RowSource, TransferOptions, run_transfer};

/// Wraps a source to stop at the next batch once `cancel` is set and to
/// report rows as they are read.
struct ProgressSource<'a, S> {
    inner: S,
    progress: Option<&'a Arc<DumpProgress>>,
    cancel: Option<&'a Arc<AtomicBool>>,
}

#[async_trait]
impl<S: RowSource> RowSource for ProgressSource<'_, S> {
    async fn columns(&mut self) -> Result<Vec<Column>> {
        self.inner.columns().await
    }

    async fn next_batch(&mut self, max_rows: usize) -> Result<Vec<Row>> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(Error::Cancelled);
        }
        let batch = self.inner.next_batch(max_rows).await?;
        if let Some(p) = self.progress {
            p.rows_written
                .fetch_add(batch.len() as u64, Ordering::Relaxed);
        }
        Ok(batch)
    }
}

/// Output format for [`dump_table_fast`] and [`dump_schema_parallel`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DumpFormat {
    /// PostgreSQL `COPY ... TO STDOUT (FORMAT csv, HEADER true)` when
    /// available; falls back to CSV export on MySQL/SQLite.
    #[default]
    FastCsv,
    /// PostgreSQL `COPY ... TO STDOUT (FORMAT binary)` when available; falls
    /// back to CSV export on MySQL/SQLite.
    PgBinary,
    /// Batched multi-row SQL `INSERT` statements.
    SqlInsert,
}

impl DumpFormat {
    pub fn extension(self, gzip: bool) -> &'static str {
        let base = match self {
            DumpFormat::FastCsv => "csv",
            DumpFormat::PgBinary => "pgbin",
            DumpFormat::SqlInsert => "sql",
        };
        if gzip {
            match self {
                DumpFormat::FastCsv => "csv.gz",
                DumpFormat::PgBinary => "pgbin.gz",
                DumpFormat::SqlInsert => "sql.gz",
            }
        } else {
            base
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpOptions {
    pub format: DumpFormat,
    /// Gzip-compress output on the fly.
    pub gzip: bool,
    /// Rows per batch when falling back to [`DriverSource`] (default 10,000).
    pub batch_size: usize,
    /// Number of tables to dump concurrently in [`dump_schema_parallel`].
    pub jobs: usize,
}

impl Default for DumpOptions {
    fn default() -> Self {
        Self {
            format: DumpFormat::FastCsv,
            gzip: true,
            batch_size: 10_000,
            jobs: 4,
        }
    }
}

/// Live progress shared with the caller/UI.
#[derive(Debug, Default)]
pub struct DumpProgress {
    pub bytes_written: AtomicU64,
    pub rows_written: AtomicU64,
    pub tables_done: AtomicU64,
    pub tables_total: AtomicU64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DumpStats {
    pub bytes_written: u64,
    pub rows_written: Option<u64>,
    pub used_copy_out: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaDumpStats {
    pub tables_dumped: usize,
    pub bytes_written: u64,
    pub failed: Vec<(String, String)>,
}

/// Opens a connection for a parallel dump worker.
pub type ConnectionOpener =
    Arc<dyn Fn() -> BoxFuture<'static, Result<Arc<dyn Connection>>> + Send + Sync>;

enum RawWriter {
    Plain(BufWriter<File>),
    Gzip(Box<GzEncoder<BufWriter<File>>>),
}

impl RawWriter {
    fn create(path: &Path, gzip: bool) -> io::Result<Self> {
        let file = File::create(path)?;
        let buf = BufWriter::with_capacity(256 * 1024, file);
        if gzip {
            Ok(Self::Gzip(Box::new(GzEncoder::new(
                buf,
                Compression::fast(),
            ))))
        } else {
            Ok(Self::Plain(buf))
        }
    }

    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        match self {
            Self::Plain(w) => w.write_all(data),
            Self::Gzip(w) => w.write_all(data),
        }
    }

    fn finish(self) -> io::Result<()> {
        match self {
            Self::Plain(mut w) => w.flush(),
            Self::Gzip(w) => w.finish()?.flush(),
        }
    }
}

fn io_err(e: impl ToString) -> Error {
    Error::Query(QueryError::new(e.to_string()))
}

fn temp_path_for(path: &Path) -> PathBuf {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".part");
    PathBuf::from(tmp)
}

fn qualified_table(conn: &dyn Connection, schema: Option<&str>, table: &str) -> String {
    match schema.filter(|s| !s.is_empty()) {
        Some(s) => format!("{}.{}", conn.quote_ident(s), conn.quote_ident(table)),
        None => conn.quote_ident(table),
    }
}

fn copy_sql(
    conn: &dyn Connection,
    schema: Option<&str>,
    table: &str,
    format: DumpFormat,
) -> Option<String> {
    if conn.kind() != DriverKind::Postgres {
        return None;
    }
    let qualified = qualified_table(conn, schema, table);
    match format {
        DumpFormat::FastCsv => Some(format!(
            "COPY {qualified} TO STDOUT (FORMAT csv, HEADER true)"
        )),
        DumpFormat::PgBinary => Some(format!("COPY {qualified} TO STDOUT (FORMAT binary)")),
        DumpFormat::SqlInsert => None,
    }
}

/// Dump a single table to `path` using the fastest available path for `conn`.
pub async fn dump_table_fast(
    conn: Arc<dyn Connection>,
    schema: Option<&str>,
    table: &str,
    path: impl AsRef<Path>,
    options: &DumpOptions,
    progress: Option<&Arc<DumpProgress>>,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<DumpStats> {
    let path = path.as_ref();
    if !conn.kind().is_sql() {
        return Err(Error::Unsupported(format!(
            "{} cannot be dumped table by table; export a query result instead",
            conn.kind()
        )));
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(io_err)?;
    }

    if let Some(sql) = copy_sql(&*conn, schema, table, options.format) {
        match conn.copy_out(&sql).await {
            Ok(mut stream) => {
                let tmp = temp_path_for(path);
                let mut writer = RawWriter::create(&tmp, options.gzip).map_err(io_err)?;
                let mut bytes = 0u64;

                while let Some(chunk) = stream.next().await {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        drop(writer);
                        let _ = fs::remove_file(&tmp);
                        return Err(Error::Cancelled);
                    }
                    let data = match chunk {
                        Ok(d) => d,
                        Err(e) => {
                            drop(writer);
                            let _ = fs::remove_file(&tmp);
                            return Err(e);
                        }
                    };
                    if let Err(e) = writer.write_all(&data) {
                        drop(writer);
                        let _ = fs::remove_file(&tmp);
                        return Err(io_err(e));
                    }
                    let len = data.len() as u64;
                    bytes += len;
                    if let Some(p) = progress {
                        p.bytes_written.fetch_add(len, Ordering::Relaxed);
                    }
                }

                if let Err(e) = writer.finish() {
                    let _ = fs::remove_file(&tmp);
                    return Err(io_err(e));
                }
                fs::rename(&tmp, path).map_err(io_err)?;
                return Ok(DumpStats {
                    bytes_written: bytes,
                    rows_written: None,
                    used_copy_out: true,
                });
            }
            Err(Error::Unsupported(_)) => {
                // Fall back to batched DriverSource below.
            }
            Err(e) => return Err(e),
        }
    }

    let export_fmt = match options.format {
        DumpFormat::FastCsv | DumpFormat::PgBinary => Format::Csv,
        DumpFormat::SqlInsert => Format::SqlInsert,
    };
    let mut export_opts = ExportOptions::default();
    if export_fmt == Format::SqlInsert {
        export_opts.table = match schema.filter(|s| !s.is_empty()) {
            Some(s) => format!("{s}.{table}"),
            None => table.to_string(),
        };
        export_opts.dialect = match conn.kind() {
            DriverKind::Postgres => rowlens_sql::Dialect::Postgres,
            DriverKind::MySql => rowlens_sql::Dialect::MySql,
            DriverKind::Sqlite => rowlens_sql::Dialect::Sqlite,
            DriverKind::SqlServer => rowlens_sql::Dialect::SqlServer,
            // Refused at the top of this function.
            DriverKind::MongoDb | DriverKind::Redis => rowlens_sql::Dialect::Postgres,
        };
        export_opts.rows_per_insert = 1000;
        export_opts.identity_insert = true;
    }

    let mut source = ProgressSource {
        inner: DriverSource::table(conn, schema, table).with_fetch_size(options.batch_size.max(1)),
        progress,
        cancel,
    };
    let mut sink = ExportSink::new(path, export_fmt, export_opts, options.gzip);
    let transfer_opts = TransferOptions {
        batch_size: options.batch_size.max(1),
        ..Default::default()
    };

    let stats = match run_transfer(&mut source, &mut sink, &transfer_opts).await {
        Ok(stats) => stats,
        Err(e) => {
            let _ = fs::remove_file(path);
            return Err(e);
        }
    };

    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        let _ = fs::remove_file(path);
        return Err(Error::Cancelled);
    }

    let bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if let Some(p) = progress {
        p.bytes_written.fetch_add(bytes, Ordering::Relaxed);
    }
    Ok(DumpStats {
        bytes_written: bytes,
        rows_written: Some(stats.rows_written),
        used_copy_out: false,
    })
}

/// Dump a list of tables concurrently into `dir_path` using up to
/// `options.jobs` parallel connections.
pub async fn dump_schema_parallel(
    opener: ConnectionOpener,
    schema: Option<String>,
    tables: Vec<String>,
    dir_path: impl AsRef<Path>,
    options: DumpOptions,
    progress: Option<Arc<DumpProgress>>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<SchemaDumpStats> {
    let dir_path = dir_path.as_ref().to_path_buf();
    fs::create_dir_all(&dir_path).map_err(io_err)?;

    if let Some(p) = &progress {
        p.tables_total.store(tables.len() as u64, Ordering::Relaxed);
    }

    let jobs = options.jobs.max(1);
    let ext = options.format.extension(options.gzip);

    let results: Vec<(String, Result<DumpStats>)> = futures::stream::iter(tables)
        .map(|table| {
            let opener = opener.clone();
            let schema = schema.clone();
            let dir_path = dir_path.clone();
            let options = options.clone();
            let progress = progress.clone();
            let cancel = cancel.clone();
            async move {
                if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return (table, Err(Error::Cancelled));
                }
                let conn = match opener().await {
                    Ok(c) => c,
                    Err(e) => return (table, Err(e)),
                };
                let safe_name = table.replace(['/', '\\'], "_");
                let file_path = dir_path.join(format!("{safe_name}.{ext}"));
                let res = dump_table_fast(
                    conn,
                    schema.as_deref(),
                    &table,
                    file_path,
                    &options,
                    progress.as_ref(),
                    cancel.as_ref(),
                )
                .await;
                if let Some(p) = &progress {
                    p.tables_done.fetch_add(1, Ordering::Relaxed);
                }
                (table, res)
            }
        })
        .buffer_unordered(jobs)
        .collect()
        .await;

    if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(Error::Cancelled);
    }

    let mut summary = SchemaDumpStats::default();
    for (table, res) in results {
        match res {
            Ok(stats) => {
                summary.tables_dumped += 1;
                summary.bytes_written += stats.bytes_written;
            }
            Err(e) => {
                summary.failed.push((table, e.to_string()));
            }
        }
    }
    Ok(summary)
}

/// Merge `ddl_header`, per-table `.sql` files and `ddl_footer` (foreign keys,
/// sequence resets — whatever must run after the data) into a single `.sql`
/// (or `.sql.gz`) file atomically via a `.part` temporary file, returning the
/// final file size in bytes.
pub fn merge_sql_files(
    out_file: &Path,
    ddl_header: &str,
    part_files: &[PathBuf],
    ddl_footer: &str,
    gzip: bool,
) -> io::Result<u64> {
    let tmp_out = temp_path_for(out_file);
    let mut writer = RawWriter::create(&tmp_out, gzip)?;
    writer.write_all(ddl_header.as_bytes())?;
    for part in part_files {
        if part.exists() {
            let mut src = File::open(part)?;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = io::Read::read(&mut src, &mut buf)?;
                if n == 0 {
                    break;
                }
                writer.write_all(&buf[..n])?;
            }
            writer.write_all(b"\n")?;
        }
    }
    writer.write_all(ddl_footer.as_bytes())?;
    writer.finish()?;
    fs::rename(&tmp_out, out_file)?;
    Ok(fs::metadata(out_file)?.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use futures::stream;
    use rowlens_core::{ByteStream, CancelHandle, ColumnInfo, QueryStream, TableInfo};
    use std::sync::atomic::AtomicUsize;

    struct DummyCancel;
    #[async_trait]
    impl CancelHandle for DummyCancel {
        async fn cancel(&self) -> Result<()> {
            Ok(())
        }
    }

    struct MockPgCopyConn {
        chunks: Vec<Vec<u8>>,
        last_sql: std::sync::Mutex<Option<String>>,
    }

    #[async_trait]
    impl Connection for MockPgCopyConn {
        fn kind(&self) -> DriverKind {
            DriverKind::Postgres
        }
        async fn server_version(&self) -> Result<String> {
            Ok("PostgreSQL 17".into())
        }
        async fn ping(&self) -> Result<()> {
            Ok(())
        }
        async fn execute(&self, _sql: &str, _batch_size: usize) -> Result<QueryStream> {
            Err(Error::Unsupported("not used".into()))
        }
        async fn copy_out(&self, sql: &str) -> Result<ByteStream> {
            *self.last_sql.lock().unwrap() = Some(sql.to_string());
            let items = self.chunks.clone().into_iter().map(Ok);
            Ok(stream::iter(items).boxed())
        }
        fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
            Arc::new(DummyCancel)
        }
        async fn list_schemas(&self) -> Result<Vec<String>> {
            Ok(vec![])
        }
        async fn list_tables(&self, _schema: &str) -> Result<Vec<TableInfo>> {
            Ok(vec![])
        }
        async fn list_columns(&self, _schema: &str) -> Result<Vec<ColumnInfo>> {
            Ok(vec![])
        }
        async fn current_schema(&self) -> Result<Option<String>> {
            Ok(None)
        }
    }

    #[tokio::test]
    async fn copy_out_streams_directly_to_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("users.csv");
        let conn = Arc::new(MockPgCopyConn {
            chunks: vec![b"id,name\n".to_vec(), b"1,alice\n2,bob\n".to_vec()],
            last_sql: std::sync::Mutex::new(None),
        });
        let progress = Arc::new(DumpProgress::default());
        let opts = DumpOptions {
            format: DumpFormat::FastCsv,
            gzip: false,
            ..Default::default()
        };

        let stats = dump_table_fast(
            conn.clone(),
            Some("public"),
            "users",
            &out,
            &opts,
            Some(&progress),
            None,
        )
        .await
        .unwrap();

        assert!(stats.used_copy_out);
        assert_eq!(stats.bytes_written, 22);
        assert_eq!(progress.bytes_written.load(Ordering::Relaxed), 22);
        assert_eq!(
            conn.last_sql.lock().unwrap().as_deref(),
            Some("COPY \"public\".\"users\" TO STDOUT (FORMAT csv, HEADER true)")
        );
        assert_eq!(
            fs::read_to_string(&out).unwrap(),
            "id,name\n1,alice\n2,bob\n"
        );
    }

    #[tokio::test]
    async fn parallel_schema_dump_writes_all_tables() {
        let dir = tempfile::tempdir().unwrap();
        let opened = Arc::new(AtomicUsize::new(0));
        let opened_ref = opened.clone();
        let opener: ConnectionOpener = Arc::new(move || {
            let opened_ref = opened_ref.clone();
            Box::pin(async move {
                opened_ref.fetch_add(1, Ordering::Relaxed);
                let conn: Arc<dyn Connection> = Arc::new(MockPgCopyConn {
                    chunks: vec![b"id\n1\n".to_vec()],
                    last_sql: std::sync::Mutex::new(None),
                });
                Ok(conn)
            })
        });

        let progress = Arc::new(DumpProgress::default());
        let opts = DumpOptions {
            format: DumpFormat::FastCsv,
            gzip: false,
            jobs: 2,
            ..Default::default()
        };
        let summary = dump_schema_parallel(
            opener,
            Some("public".into()),
            vec!["a".into(), "b".into(), "c".into()],
            dir.path(),
            opts,
            Some(progress.clone()),
            None,
        )
        .await
        .unwrap();

        assert_eq!(summary.tables_dumped, 3);
        assert!(summary.failed.is_empty());
        assert_eq!(opened.load(Ordering::Relaxed), 3);
        assert_eq!(progress.tables_done.load(Ordering::Relaxed), 3);
        assert!(dir.path().join("a.csv").exists());
        assert!(dir.path().join("b.csv").exists());
        assert!(dir.path().join("c.csv").exists());
    }
}
