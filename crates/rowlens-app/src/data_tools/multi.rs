//! Multi-table transfer (no UI): copy a set of tables of one schema to
//! another connection, creating the missing ones with mapped types, in
//! foreign-key dependency order, foreign keys added after the data, counts
//! verified per table.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures::StreamExt as _;
use futures::future::BoxFuture;
use rowlens_core::{Connection, DriverKind, Error, Value};
use rowlens_meta::{Table, generate_table_ddl};
use rowlens_sql::Dialect;
use rowlens_transfer::{DriverSink, DriverSource, ImportMode, TransferOptions, run_transfer};

use super::endpoint::{Progress, Tracked};
use super::logic::{dependency_levels, foreign_key_statements, prepare_names, transfer_table};
use super::query;
use crate::tools::dialect_of;

/// Opens a new session (and whatever must stay alive with it, e.g. an SSH
/// tunnel).
pub type Opener = Arc<
    dyn Fn() -> BoxFuture<
            'static,
            rowlens_core::Result<(Arc<dyn Connection>, Arc<dyn std::any::Any + Send + Sync>)>,
        > + Send
        + Sync,
>;

#[derive(Debug, Clone, PartialEq)]
pub enum TableState {
    Pending,
    Creating,
    Copying,
    Done,
    Failed(String),
    Skipped(String),
}

/// Live status of one table (shared with the UI).
#[derive(Debug, Clone)]
pub struct TableStatus {
    pub name: String,
    pub state: TableState,
    pub created: bool,
    pub source_rows: Option<u64>,
    pub written: Option<u64>,
    pub verified: Option<u64>,
    /// Rows read so far (live).
    pub rows: Arc<AtomicU64>,
}

impl TableStatus {
    pub fn ok(&self) -> bool {
        self.state == TableState::Done
            && self.source_rows.is_some()
            && self.source_rows == self.verified
    }
}

#[derive(Debug, Clone)]
pub struct MultiOptions {
    pub source_schema: String,
    pub target_schema: String,
    pub tables: Vec<String>,
    pub batch_size: usize,
    pub create_missing: bool,
    /// Empty existing target tables first (children before parents).
    pub truncate: bool,
    /// Re-create the foreign keys of created tables after the data.
    pub foreign_keys: bool,
    /// Tables copied at the same time (within one dependency level).
    pub parallel: usize,
}

/// The shared state of a run.
#[derive(Clone, Default)]
pub struct MultiRun {
    pub tables: Arc<Mutex<Vec<TableStatus>>>,
    pub log: Arc<Mutex<Vec<String>>>,
    pub cancel: Arc<AtomicBool>,
}

impl MultiRun {
    fn say(&self, line: impl Into<String>) {
        self.log.lock().unwrap().push(line.into());
    }

    fn set(&self, name: &str, f: impl FnOnce(&mut TableStatus)) {
        if let Some(t) = self
            .tables
            .lock()
            .unwrap()
            .iter_mut()
            .find(|t| t.name == name)
        {
            f(t);
        }
    }
}

async fn count(conn: &dyn Connection, qualified: &str) -> rowlens_core::Result<u64> {
    let rows = query(conn, &format!("SELECT COUNT(*) FROM {qualified}")).await?;
    Ok(match rows.first().and_then(|r| r.first()) {
        Some(Value::Int(n)) => *n as u64,
        Some(Value::Decimal(s) | Value::Text(s)) => s.parse().unwrap_or(0),
        _ => 0,
    })
}

fn qualify(conn: &dyn Connection, schema: &str, table: &str) -> String {
    if schema.is_empty() {
        conn.quote_ident(table)
    } else {
        format!("{}.{}", conn.quote_ident(schema), conn.quote_ident(table))
    }
}

/// The plan: source definitions (in the selection's order) and the
/// definitions to create on the target (types mapped, names fixed).
pub struct Plan {
    pub source: Vec<Table>,
    pub target: Vec<Table>,
    pub existing: HashSet<String>,
    pub to: Dialect,
}

impl Plan {
    /// DDL of the tables to create (preview).
    pub fn script(&self, options: &MultiOptions) -> String {
        let mut out = String::new();
        let levels = dependency_levels(&self.source);
        let order: Vec<usize> = levels.into_iter().flatten().collect();
        if options.truncate {
            // As in `run`: children before parents.
            for &i in order.iter().rev() {
                let name = &self.target[i].name;
                if self.existing.contains(name) {
                    let q = rowlens_sql::quote_ident(self.to, name);
                    let table = match options.target_schema.as_str() {
                        "" => q,
                        schema => format!("{}.{q}", rowlens_sql::quote_ident(self.to, schema)),
                    };
                    out.push_str(&format!("DELETE FROM {table};\n"));
                }
            }
        }
        for &i in &order {
            let t = &self.target[i];
            if self.existing.contains(&t.name) {
                out.push_str(&format!(
                    "-- {} exists on the target: rows are added to it\n",
                    t.name
                ));
                continue;
            }
            if !options.create_missing {
                out.push_str(&format!(
                    "-- {} is missing on the target: skipped\n",
                    t.name
                ));
                continue;
            }
            out.push_str(&generate_table_ddl(
                self.to,
                Some(&options.target_schema),
                t,
            ));
            out.push_str("\n\n");
        }
        if options.foreign_keys && options.create_missing {
            let available = self.available();
            for &i in &order {
                if self.existing.contains(&self.target[i].name) {
                    continue;
                }
                let (sql, skipped) = foreign_key_statements(
                    &self.source[i],
                    self.to,
                    &options.target_schema,
                    &self.target[i].name,
                    &available,
                );
                for s in sql {
                    out.push_str(&s);
                    out.push('\n');
                }
                for s in skipped {
                    out.push_str(&format!("-- foreign key not re-created: {s}\n"));
                }
            }
        }
        out
    }

    fn available(&self) -> HashSet<String> {
        self.target
            .iter()
            .map(|t| t.name.clone())
            .chain(self.existing.iter().cloned())
            .collect()
    }
}

/// Read the selected tables and what already exists on the target.
pub async fn plan(
    source: &dyn Connection,
    target: &dyn Connection,
    options: &MultiOptions,
) -> rowlens_core::Result<Plan> {
    let from = dialect_of(source.kind());
    let to = dialect_of(target.kind());
    let objects = rowlens_introspect::introspect_schema(source, &options.source_schema).await?;
    let mut tables = Vec::new();
    for name in &options.tables {
        let t = objects
            .tables
            .iter()
            .find(|t| &t.name == name)
            .ok_or_else(|| {
                Error::Config(format!(
                    "table {}.{name} not found on the source",
                    options.source_schema
                ))
            })?;
        tables.push(t.clone());
    }
    let existing: HashSet<String> =
        match rowlens_introspect::introspect_schema(target, &options.target_schema).await {
            Ok(o) => o.tables.into_iter().map(|t| t.name).collect(),
            Err(_) => HashSet::new(),
        };
    let mut target_tables: Vec<Table> = tables
        .iter()
        .map(|t| transfer_table(t, from, to, &t.name))
        .collect();
    prepare_names(&mut target_tables, from, to);
    Ok(Plan {
        source: tables,
        target: target_tables,
        existing,
        to,
    })
}

/// Copy the tables. The run state is updated as it goes; the result is an
/// error only when the run could not start or set up the target.
pub async fn run(
    open_source: Opener,
    open_target: Opener,
    options: MultiOptions,
    state: MultiRun,
) -> rowlens_core::Result<()> {
    let (src, _keep_src) = open_source().await?;
    let (tgt, _keep_tgt) = open_target().await?;
    let plan = plan(&*src, &*tgt, &options).await?;
    *state.tables.lock().unwrap() = plan
        .source
        .iter()
        .map(|t| TableStatus {
            name: t.name.clone(),
            state: TableState::Pending,
            created: false,
            source_rows: None,
            written: None,
            verified: None,
            rows: Arc::new(AtomicU64::new(0)),
        })
        .collect();
    let levels = dependency_levels(&plan.source);
    let schema = options.target_schema.clone();

    // 1. Target schema and missing tables (no foreign keys yet).
    if options.create_missing && tgt.kind() == DriverKind::Postgres && !schema.is_empty() {
        query(
            &*tgt,
            &format!("CREATE SCHEMA IF NOT EXISTS {}", tgt.quote_ident(&schema)),
        )
        .await?;
    }
    let mut created: HashSet<String> = HashSet::new();
    for &i in levels.iter().flatten() {
        let t = &plan.target[i];
        if plan.existing.contains(&t.name) {
            continue;
        }
        if !options.create_missing {
            state.set(&t.name, |s| {
                s.state = TableState::Skipped("missing on the target".into())
            });
            continue;
        }
        state.set(&t.name, |s| s.state = TableState::Creating);
        let ddl = generate_table_ddl(plan.to, Some(&schema), t);
        let stmts: Vec<String> = rowlens_sql::split(&ddl, plan.to)
            .into_iter()
            .map(|s| s.text)
            .collect();
        match super::run_script(tgt.clone(), stmts).await {
            Ok(_) => {
                created.insert(t.name.clone());
                state.set(&t.name, |s| {
                    s.created = true;
                    s.state = TableState::Pending
                });
                state.say(format!("created {}", t.name));
            }
            Err(e) => {
                state.set(&t.name, |s| s.state = TableState::Failed(e.to_string()));
                state.say(format!("cannot create {}: {e}", t.name));
            }
        }
    }

    // 2. Empty existing tables, children first, in one transaction where
    //    possible.
    if options.truncate {
        let stmts: Vec<String> = levels
            .iter()
            .flatten()
            .rev()
            .map(|&i| &plan.target[i].name)
            .filter(|n| plan.existing.contains(*n))
            .map(|n| format!("DELETE FROM {}", qualify(&*tgt, &schema, n)))
            .collect();
        if !stmts.is_empty() {
            super::run_script(tgt.clone(), stmts).await?;
            state.say("emptied the existing target tables");
        }
    }

    // 3. Copy, level by level (parents before children).
    let parallel = options.parallel.max(1);
    for level in &levels {
        let jobs: Vec<String> = level
            .iter()
            .map(|&i| plan.source[i].name.clone())
            .filter(|n| {
                let s = state.tables.lock().unwrap();
                s.iter()
                    .any(|t| &t.name == n && t.state == TableState::Pending)
            })
            .collect();
        let mut stream = futures::stream::iter(jobs.into_iter().map(|name| {
            let (open_source, open_target) = (open_source.clone(), open_target.clone());
            let (state, options) = (state.clone(), options.clone());
            async move {
                let result = copy_table(&name, open_source, open_target, &options, &state).await;
                if let Err(e) = result {
                    let msg = match e {
                        Error::Cancelled => "cancelled (rolled back)".to_string(),
                        e => e.to_string(),
                    };
                    state.say(format!("{name}: {msg}"));
                    state.set(&name, |s| s.state = TableState::Failed(msg));
                }
            }
        }))
        .buffer_unordered(parallel);
        while stream.next().await.is_some() {}
        if state.cancel.load(Ordering::Relaxed) {
            for t in state.tables.lock().unwrap().iter_mut() {
                if t.state == TableState::Pending {
                    t.state = TableState::Skipped("stopped before it started".into());
                }
            }
            break;
        }
    }

    // 4. Identity sequences (PostgreSQL) and foreign keys of created tables.
    if tgt.kind() == DriverKind::Postgres {
        for t in plan.target.iter().filter(|t| created.contains(&t.name)) {
            for c in t.columns.iter().filter(|c| c.auto_increment) {
                let table = qualify(&*tgt, &schema, &t.name);
                let col = tgt.quote_ident(&c.name);
                let sql = format!(
                    "SELECT setval(pg_get_serial_sequence({}, {}), COALESCE(MAX({col}), 0) + 1, false) FROM {table}",
                    rowlens_introspect::quote_literal(DriverKind::Postgres, &table),
                    rowlens_introspect::quote_literal(DriverKind::Postgres, &c.name),
                );
                if let Err(e) = query(&*tgt, &sql).await {
                    state.say(format!("{}: identity not reset: {e}", t.name));
                }
            }
        }
    }
    if options.foreign_keys {
        let available = plan.available();
        let mut added = 0;
        for &i in levels.iter().flatten() {
            let name = &plan.target[i].name;
            if !created.contains(name) {
                continue;
            }
            let (sql, skipped) =
                foreign_key_statements(&plan.source[i], plan.to, &schema, name, &available);
            for s in skipped {
                state.say(format!("foreign key not re-created: {s}"));
            }
            if plan.to == Dialect::Sqlite && !sql.is_empty() {
                state.say(format!(
                    "{name}: SQLite cannot add foreign keys to an existing table ({} skipped)",
                    sql.len()
                ));
                continue;
            }
            for s in sql {
                match query(&*tgt, &s).await {
                    Ok(_) => added += 1,
                    Err(e) => state.say(format!("{name}: foreign key failed: {e}\n{s}")),
                }
            }
        }
        if added > 0 {
            state.say(format!(
                "added {}",
                crate::results::plural(added, "foreign key")
            ));
        }
    }
    Ok(())
}

async fn copy_table(
    name: &str,
    open_source: Opener,
    open_target: Opener,
    options: &MultiOptions,
    state: &MultiRun,
) -> rowlens_core::Result<()> {
    if state.cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    state.set(name, |s| s.state = TableState::Copying);
    let (src, _a) = open_source().await?;
    let (tgt, _b) = open_target().await?;
    let source_rows = count(&*src, &qualify(&*src, &options.source_schema, name)).await?;
    state.set(name, |s| s.source_rows = Some(source_rows));
    let rows = state
        .tables
        .lock()
        .unwrap()
        .iter()
        .find(|t| t.name == name)
        .map(|t| t.rows.clone())
        .unwrap_or_default();
    let schema = (!options.source_schema.is_empty()).then_some(options.source_schema.as_str());
    let mut source = Tracked {
        inner: DriverSource::table(src, schema, name).with_fetch_size(options.batch_size),
        progress: Progress {
            rows,
            cancel: state.cancel.clone(),
        },
        pick: None,
    };
    let target_schema =
        (!options.target_schema.is_empty()).then_some(options.target_schema.as_str());
    let mut sink = DriverSink::new(tgt, target_schema, name);
    let stats = run_transfer(
        &mut source,
        &mut sink,
        &TransferOptions {
            batch_size: options.batch_size,
            mode: ImportMode::Append,
            allow_failed_rows: false,
        },
    )
    .await?;
    state.set(name, |s| {
        s.written = Some(stats.rows_written);
        s.verified = stats.rows_verified;
        s.state = if stats.rows_read == source_rows {
            TableState::Done
        } else {
            TableState::Failed(format!(
                "read {} rows but the source counted {source_rows}",
                stats.rows_read
            ))
        };
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rowlens_core::ConnectionConfig;

    fn opener(url: String) -> Opener {
        Arc::new(move || {
            let url = url.clone();
            Box::pin(async move {
                let config = ConnectionConfig::from_url(&url)?;
                let conn = rowlens_drivers::driver_for(config.kind)
                    .ok_or_else(|| Error::Config("no driver".into()))?
                    .connect(&config)
                    .await?;
                Ok((conn, Arc::new(()) as Arc<dyn std::any::Any + Send + Sync>))
            })
        })
    }

    /// SQLite → SQLite: the preview says what the run then does.
    #[tokio::test]
    async fn the_preview_matches_the_run() {
        let dir = std::env::temp_dir().join(format!("rowlens-transfer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = |name: &str| {
            let path = dir.join(name);
            std::fs::remove_file(&path).ok();
            std::fs::File::create(&path).unwrap();
            format!("sqlite://{}", path.display())
        };
        let (from, to) = (opener(url("from.db")), opener(url("to.db")));
        let (src, _a) = from().await.unwrap();
        let (tgt, _b) = to().await.unwrap();
        for sql in [
            "CREATE TABLE parent (id INTEGER PRIMARY KEY)",
            "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent(id))",
            "CREATE TABLE extra (id INTEGER PRIMARY KEY)",
            "INSERT INTO parent VALUES (1), (2)",
            "INSERT INTO child VALUES (1, 1), (2, 2), (3, 2)",
            "INSERT INTO extra VALUES (1)",
        ] {
            query(&*src, sql).await.unwrap();
        }
        for sql in [
            "CREATE TABLE parent (id INTEGER PRIMARY KEY)",
            "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent(id))",
            "INSERT INTO parent VALUES (1)",
            "INSERT INTO child VALUES (1, 1)",
        ] {
            query(&*tgt, sql).await.unwrap();
        }
        let mut options = MultiOptions {
            source_schema: "main".into(),
            target_schema: "main".into(),
            tables: ["child", "extra", "parent"].map(String::from).to_vec(),
            batch_size: 100,
            create_missing: false,
            truncate: true,
            foreign_keys: true,
            parallel: 1,
        };
        let script = plan(&*src, &*tgt, &options).await.unwrap().script(&options);
        let at = |needle: &str| {
            script
                .find(needle)
                .unwrap_or_else(|| panic!("{needle} is not in:\n{script}"))
        };
        assert!(at("DELETE FROM \"main\".\"child\";") < at("DELETE FROM \"main\".\"parent\";"));
        assert!(script.contains("-- extra is missing on the target: skipped"));
        assert!(!script.contains("CREATE TABLE"), "{script}");

        let state = MultiRun::default();
        run(from.clone(), to.clone(), options.clone(), state.clone())
            .await
            .unwrap();
        assert_eq!(
            count(&*tgt, "child").await.unwrap(),
            3,
            "emptied, then copied"
        );
        assert_eq!(count(&*tgt, "parent").await.unwrap(), 2);
        assert!(count(&*tgt, "extra").await.is_err(), "not created");

        // Without emptying, the preview announces no DELETE and does create.
        options.truncate = false;
        options.create_missing = true;
        options.tables = vec!["extra".into()];
        let script = plan(&*src, &*tgt, &options).await.unwrap().script(&options);
        assert!(!script.contains("DELETE"), "{script}");
        assert!(script.contains("CREATE TABLE"), "{script}");

        // Stopped before anything is copied: no table is left "waiting".
        let state = MultiRun::default();
        state.cancel.store(true, Ordering::Relaxed);
        run(from, to, options, state.clone()).await.unwrap();
        assert!(
            state
                .tables
                .lock()
                .unwrap()
                .iter()
                .all(|t| !t.ok() && t.state != TableState::Pending)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// MySQL → PostgreSQL: 4 FK-linked tables into a new schema.
    #[tokio::test]
    async fn mysql_to_postgres_tables_with_foreign_keys() {
        let (Ok(my), Ok(pg)) = (
            std::env::var("ROWLENS_TEST_MYSQL_URL"),
            std::env::var("ROWLENS_TEST_PG_URL"),
        ) else {
            eprintln!("ROWLENS_TEST_MYSQL_URL / ROWLENS_TEST_PG_URL not set; skipping");
            return;
        };
        let (src, _) = opener(my.clone())().await.unwrap();
        let (tgt, _) = opener(pg.clone())().await.unwrap();
        let my_schema = ConnectionConfig::from_url(&my).unwrap().database.unwrap();
        let tables = [
            "s10b_t_items",
            "s10b_t_orders",
            "s10b_t_customers",
            "s10b_t_notes",
        ];
        for t in tables {
            query(&*src, &format!("DROP TABLE IF EXISTS {t}"))
                .await
                .ok();
        }
        query(&*tgt, "DROP SCHEMA IF EXISTS s10b_t_target CASCADE")
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE s10b_t_customers (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(40) NOT NULL, \
             vip TINYINT(1), born DATE, UNIQUE KEY uq_name (name))",
            "CREATE TABLE s10b_t_orders (id INT AUTO_INCREMENT PRIMARY KEY, customer_id INT NOT NULL, \
             total DECIMAL(10,2), placed DATETIME, \
             CONSTRAINT fk_o_c FOREIGN KEY (customer_id) REFERENCES s10b_t_customers(id))",
            "CREATE TABLE s10b_t_items (id BIGINT UNSIGNED PRIMARY KEY, order_id INT NOT NULL, \
             qty SMALLINT, price DOUBLE, KEY idx_order (order_id), \
             CONSTRAINT fk_i_o FOREIGN KEY (order_id) REFERENCES s10b_t_orders(id))",
            "CREATE TABLE s10b_t_notes (id INT PRIMARY KEY, body TEXT, KEY idx_order (id))",
            "INSERT INTO s10b_t_customers (name, vip, born) VALUES ('a', 1, '2000-01-02'), ('b', 0, NULL)",
            "INSERT INTO s10b_t_orders (customer_id, total, placed) VALUES (1, 9.99, '2024-01-01 10:00:00'), \
             (1, 1.50, NULL), (2, NULL, NULL)",
            "INSERT INTO s10b_t_items VALUES (1, 1, 2, 0.5), (2, 1, 1, 1.25), (18446744073709551615, 3, NULL, NULL)",
            "INSERT INTO s10b_t_notes VALUES (1, 'x')",
        ] {
            query(&*src, sql).await.unwrap();
        }
        let state = MultiRun::default();
        let options = MultiOptions {
            source_schema: my_schema,
            target_schema: "s10b_t_target".into(),
            tables: tables.iter().map(|s| s.to_string()).collect(),
            batch_size: 2,
            create_missing: true,
            truncate: false,
            foreign_keys: true,
            parallel: 2,
        };
        run(
            opener(my.clone()),
            opener(pg.clone()),
            options,
            state.clone(),
        )
        .await
        .unwrap();
        let status = state.tables.lock().unwrap().clone();
        let log = state.log.lock().unwrap().join("\n");
        for s in &status {
            assert!(s.ok(), "{s:?}\n{log}");
        }
        let counts: Vec<(String, Option<u64>)> = status
            .iter()
            .map(|s| (s.name.clone(), s.verified))
            .collect();
        assert!(
            counts.contains(&("s10b_t_items".into(), Some(3))),
            "{counts:?}"
        );
        let fks = query(
            &*tgt,
            "SELECT count(*) FROM information_schema.table_constraints \
             WHERE table_schema = 's10b_t_target' AND constraint_type = 'FOREIGN KEY'",
        )
        .await
        .unwrap();
        assert_eq!(fks[0][0], Value::Int(2), "{log}");
        let types = query(
            &*tgt,
            "SELECT column_name, data_type FROM information_schema.columns \
             WHERE table_schema = 's10b_t_target' AND table_name = 's10b_t_items' ORDER BY ordinal_position",
        )
        .await
        .unwrap();
        let types: Vec<String> = types
            .iter()
            .map(|r| format!("{} {}", r[0].display(), r[1].display()))
            .collect();
        assert_eq!(
            types,
            [
                "id numeric",
                "order_id integer",
                "qty smallint",
                "price double precision"
            ]
        );
        // Identity continues after the copied ids.
        query(
            &*tgt,
            "INSERT INTO s10b_t_target.s10b_t_customers (name) VALUES ('c')",
        )
        .await
        .unwrap();

        for t in tables {
            query(&*src, &format!("DROP TABLE IF EXISTS {t}"))
                .await
                .ok();
        }
        query(&*tgt, "DROP SCHEMA s10b_t_target CASCADE")
            .await
            .unwrap();
    }
}
