//! Where a data tool reads from or writes to: the current connection,
//! another saved connection, a developer URL, or a snapshot file — plus
//! shared bits (progress tracking, row grids, file prompts).

use crate::pick;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use async_trait::async_trait;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_config::SecretStore;
use rowlens_core::{Column, Connection, ConnectionConfig, DriverKind, Error, Row};
use rowlens_sql::Dialect;
use rowlens_transfer::RowSource;

use crate::connection_manager::Choice;
use crate::connections::{self, Connections, Source};
use crate::settings::settings;
use crate::tool_ui;
use crate::tools::{ToolContext, dialect_of};

/// Developer override: extra connections by URL (comma or whitespace
/// separated), offered next to the saved ones. Passwords stay in memory.
pub const EXTRA_URLS_ENV: &str = "ROWLENS_EXTRA_DATABASE_URLS";

#[derive(Debug, Clone, PartialEq)]
pub enum EndpointId {
    Current,
    Saved(String),
    Url(String),
    Snapshot,
}

/// A connection ready to open off the UI thread.
#[derive(Clone)]
pub enum Endpoint {
    Current(Arc<Source>),
    Config {
        config: Box<ConnectionConfig>,
        secrets: Option<Arc<dyn SecretStore>>,
        trust: bool,
    },
}

impl Endpoint {
    pub fn kind(&self) -> DriverKind {
        match self {
            Endpoint::Current(s) => s.kind,
            Endpoint::Config { config, .. } => config.kind,
        }
    }

    pub fn dialect(&self) -> Dialect {
        dialect_of(self.kind())
    }

    pub fn is_production(&self) -> bool {
        let environment = match self {
            Endpoint::Current(s) => s.environment,
            Endpoint::Config { config, .. } => config.environment,
        };
        environment == rowlens_core::Environment::Production
    }

    pub fn read_only(&self) -> bool {
        match self {
            Endpoint::Current(s) => s.read_only,
            Endpoint::Config { config, .. } => config.read_only,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Endpoint::Current(s) => s.display_name(),
            Endpoint::Config { config, .. } => config.display_name(),
        }
    }

    /// Open a session on `database` (`None`: the configured one). Must run
    /// on the Tokio runtime (inside [`crate::runtime::run`]).
    pub async fn open(self, database: Option<String>) -> Result<Opened, Error> {
        match self {
            Endpoint::Current(source) => {
                let (conn, _) = source.open_database(database).await?;
                Ok(Opened {
                    conn,
                    _source: source,
                })
            }
            Endpoint::Config {
                config,
                secrets,
                trust,
            } => {
                let config = match secrets {
                    Some(secrets) => connections::resolve_password(*config, secrets).await?,
                    None => *config,
                };
                // No stored password: try without one (a server with no login,
                // or an empty password, works) and say what to do if it refuses.
                let unsaved = config.kind.is_networked() && !config.remember_password;
                let established = Source::establish(config, trust)
                    .await
                    .map_err(|e| match e {
                        Error::Connect(msg) if unsaved => Error::Connect(format!(
                            "{msg}. This connection does not remember its password: connect to it \
                         once from the toolbar with “Save password”."
                        )),
                        other => other,
                    })?;
                let source = established.source;
                let conn = if database.is_some() && database != source.database {
                    source.open_database(database).await?.0
                } else {
                    established.conn
                };
                Ok(Opened {
                    conn,
                    _source: source,
                })
            }
        }
    }
}

/// An open session; keeps its source (SSH tunnel) alive.
pub struct Opened {
    pub conn: Arc<dyn Connection>,
    _source: Arc<Source>,
}

fn extra_urls() -> Vec<String> {
    std::env::var(EXTRA_URLS_ENV)
        .unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Redact the password of a URL for display.
fn url_label(url: &str) -> String {
    match ConnectionConfig::from_url(url) {
        Ok(c) => format!("{} (URL)", c.display_target()),
        Err(_) => "invalid URL".into(),
    }
}

pub fn endpoint_choices(with_snapshot: bool) -> Vec<Choice<EndpointId>> {
    let mut items = vec![Choice::new(EndpointId::Current, "Current connection")];
    let store = Connections::load();
    // The data tools read and write SQL tables.
    for c in store.list().into_iter().filter(|c| c.kind.is_sql()) {
        items.push(Choice::new(
            EndpointId::Saved(c.id.clone()),
            format!("Saved: {}", c.display_name()),
        ));
    }
    for url in extra_urls() {
        let label = url_label(&url);
        items.push(Choice::new(EndpointId::Url(url), label));
    }
    if with_snapshot {
        items.push(Choice::new(EndpointId::Snapshot, "Snapshot file…"));
    }
    items
}

/// What a picker resolved to.
pub enum Resolved {
    Connection {
        endpoint: Endpoint,
        database: Option<String>,
        schema: String,
        table: String,
    },
    Snapshot(PathBuf),
}

/// Connection + database + schema (+ table) inputs for one side of a tool.
pub struct EndpointPicker {
    ctx: ToolContext,
    pub select: Entity<SelectState<SearchableVec<Choice<EndpointId>>>>,
    pub database: Entity<InputState>,
    pub schema: Entity<InputState>,
    pub table: Option<Entity<InputState>>,
    pub snapshot: Option<Entity<InputState>>,
    id: &'static str,
    names: NamesCache,
    config: RefCell<Option<(EndpointId, Option<ConnectionConfig>)>>,
    _watch: Subscription,
}

impl EndpointPicker {
    pub fn new(
        id: &'static str,
        ctx: ToolContext,
        with_table: bool,
        with_snapshot: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let select = cx.new(|cx| {
            SelectState::new(
                endpoint_choices(with_snapshot),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
            .searchable(true)
        });
        let (db, schema) = current_defaults(&ctx, cx);
        let input =
            |placeholder: &'static str, value: String, window: &mut Window, cx: &mut App| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(value)
                })
            };
        let database = input("database (default)", db.unwrap_or_default(), window, cx);
        let schema = input("schema", schema, window, cx);
        let table = with_table.then(|| input("table", String::new(), window, cx));
        let snapshot =
            with_snapshot.then(|| input("snapshot .json path", String::new(), window, cx));
        // Another connection: the database/schema/table typed for the old
        // one do not apply (keeping them silently pointed a transfer back
        // at the source file), so reset them to the new connection's own.
        let _watch = {
            let (ctx, database, schema, table) =
                (ctx.clone(), database.clone(), schema.clone(), table.clone());
            window.subscribe(
                &select,
                cx,
                move |_, event: &SelectEvent<SearchableVec<Choice<EndpointId>>>, window, cx| {
                    let SelectEvent::Confirm(Some(id)) = event else {
                        return;
                    };
                    let (db, sc) = match id {
                        EndpointId::Snapshot => return,
                        EndpointId::Current => current_defaults(&ctx, cx),
                        other => match config_endpoint(other, cx) {
                            Ok(Endpoint::Config { config, .. }) => {
                                let sc = match config.kind {
                                    DriverKind::Postgres => "public".to_string(),
                                    DriverKind::Sqlite => "main".to_string(),
                                    DriverKind::SqlServer => "dbo".to_string(),
                                    DriverKind::MySql | DriverKind::MongoDb => {
                                        config.database.clone().unwrap_or_default()
                                    }
                                    DriverKind::Redis => "keys".to_string(),
                                };
                                (config.database.clone(), sc)
                            }
                            _ => (None, String::new()),
                        },
                    };
                    database.update(cx, |i, cx| i.set_value(db.unwrap_or_default(), window, cx));
                    schema.update(cx, |i, cx| i.set_value(sc, window, cx));
                    if let Some(t) = &table {
                        t.update(cx, |i, cx| i.set_value("", window, cx));
                    }
                    window.refresh();
                },
            )
        };
        Self {
            ctx,
            select,
            database,
            schema,
            table,
            snapshot,
            id,
            names: NamesCache::default(),
            config: RefCell::default(),
            _watch,
        }
    }

    /// Whether both pickers name the same connection, database and schema
    /// (and table, when both have one): comparing or copying a place onto
    /// itself does nothing useful and, for a transfer, harms the data.
    pub fn same_place(&self, other: &EndpointPicker, cx: &App) -> bool {
        let text = |e: &Entity<InputState>| e.read(cx).value().trim().to_ascii_lowercase();
        let tables_differ = match (&self.table, &other.table) {
            (Some(x), Some(y)) => text(x) != text(y),
            _ => false,
        };
        self.place(cx).is_some()
            && self.place(cx) == other.place(cx)
            && text(&self.schema) == text(&other.schema)
            && !tables_differ
    }

    /// Whether this picker names `database`.`schema` on the current
    /// connection (directly, or through a saved entry for the same server).
    pub fn is_current_place(&self, database: &str, schema: &str, cx: &App) -> bool {
        let here = config_place(&self.ctx.source, database);
        let same = match self.place(cx) {
            // A MySQL schema is a database: whichever one the session started
            // in, the schema alone says where the tables are.
            Some(place) if self.ctx.source.kind == DriverKind::MySql => place.0 == here.0,
            place => place == Some(here),
        };
        same && self
            .schema
            .read(cx)
            .value()
            .trim()
            .eq_ignore_ascii_case(schema.trim())
    }

    /// The server (or SQLite file) and database this picker points at, so
    /// "Saved: x" and the current connection to x count as one place.
    fn place(&self, cx: &App) -> Option<(String, String)> {
        let config = self.config(cx)?;
        Some(config_place(&config, &self.database.read(cx).value()))
    }

    pub fn is_snapshot(&self, cx: &App) -> bool {
        self.select.read(cx).selected_value() == Some(&EndpointId::Snapshot)
    }

    /// Where SQL meant for this side belongs in a console. `None` for a
    /// snapshot or an unsaved URL, which have no connection in the explorer.
    pub fn console_target(&self, cx: &App) -> Option<crate::tools::ConsoleTarget> {
        let conn_id = match self.select.read(cx).selected_value()? {
            EndpointId::Current => None,
            EndpointId::Saved(id) => Some(id.clone()),
            EndpointId::Url(_) | EndpointId::Snapshot => return None,
        };
        let database =
            Some(self.database.read(cx).value().trim().to_string()).filter(|s| !s.is_empty());
        Some(crate::tools::ConsoleTarget { conn_id, database })
    }

    pub fn resolve(&self, cx: &App) -> Result<Resolved, String> {
        let id = self
            .select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or(EndpointId::Current);
        let text = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        let endpoint = match id {
            EndpointId::Snapshot => {
                let path = self.snapshot.as_ref().map(text).unwrap_or_default();
                if path.is_empty() {
                    return Err("Enter the snapshot file path (or Browse…).".into());
                }
                return Ok(Resolved::Snapshot(PathBuf::from(path)));
            }
            EndpointId::Current => Endpoint::Current(self.ctx.source.clone()),
            other => config_endpoint(&other, cx)?,
        };
        let database = Some(text(&self.database)).filter(|s| !s.is_empty());
        let mut schema = text(&self.schema);
        if schema.is_empty() {
            schema = match endpoint.kind() {
                DriverKind::Postgres => "public".into(),
                DriverKind::Sqlite => "main".into(),
                DriverKind::SqlServer => "dbo".into(),
                DriverKind::MySql | DriverKind::MongoDb => database.clone().unwrap_or_default(),
                DriverKind::Redis => "keys".into(),
            };
        }
        if schema.is_empty() {
            return Err("Enter a schema (database on MySQL).".into());
        }
        let table = self.table.as_ref().map(text).unwrap_or_default();
        Ok(Resolved::Connection {
            endpoint,
            database,
            schema,
            table,
        })
    }

    /// Forget what is remembered about the picked connection (it may have been
    /// edited since).
    pub fn refresh(&self) {
        self.config.borrow_mut().take();
    }

    /// Settings of the picked connection, read once per pick: this is asked
    /// on every frame.
    fn config(&self, cx: &App) -> Option<ConnectionConfig> {
        let id = self
            .select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or(EndpointId::Current);
        match id {
            EndpointId::Snapshot => None,
            EndpointId::Current => Some((*self.ctx.source).clone()),
            other => {
                if let Some((known, config)) = &*self.config.borrow()
                    && *known == other
                {
                    return config.clone();
                }
                let config = match config_endpoint(&other, cx) {
                    Ok(Endpoint::Config { config, .. }) => Some(*config),
                    _ => None,
                };
                *self.config.borrow_mut() = Some((other, config.clone()));
                config
            }
        }
    }

    pub fn kind(&self, cx: &App) -> Option<DriverKind> {
        self.config(cx).map(|c| c.kind)
    }

    pub fn environment(&self, cx: &App) -> Option<rowlens_core::Environment> {
        self.config(cx).map(|c| c.environment)
    }

    /// Name of the picked connection, for sentences.
    pub fn name(&self, cx: &App) -> Option<String> {
        self.config(cx).map(|c| c.display_name())
    }

    /// Names of the current connection come from its loaded metadata (`local`);
    /// another connection is asked in the background.
    fn names_of(
        &self,
        local: pick::Source,
        key: fn(Option<String>, String) -> NamesKey,
        cx: &App,
    ) -> pick::Source {
        let current = self
            .select
            .read(cx)
            .selected_value()
            .is_none_or(|v| *v == EndpointId::Current);
        if current {
            return local;
        }
        let (select, database, schema, cache) = (
            self.select.clone(),
            self.database.clone(),
            self.schema.clone(),
            self.names.clone(),
        );
        Rc::new(move |cx: &mut App| {
            let Some(id) = select.read(cx).selected_value().cloned() else {
                return pick::Options::Loading;
            };
            let endpoint = match config_endpoint(&id, cx) {
                Ok(e) => e,
                Err(why) => return pick::Options::Unavailable(why),
            };
            let db = Some(database.read(cx).value().trim().to_owned()).filter(|d| !d.is_empty());
            let schema = schema.read(cx).value().trim().to_owned();
            if matches!(key(None, String::new()), NamesKey::Tables(..)) && schema.is_empty() {
                return pick::Options::Unavailable("Pick a schema first".into());
            }
            remote_names(&cache, endpoint, format!("{id:?}"), key(db, schema), cx)
        })
    }

    fn database_dropdown(&self, cx: &App) -> Div {
        pick::dropdown(
            SharedString::from(format!("{}-db-pick", self.id)),
            &self.database,
            130.,
            "Pick a database",
            self.names_of(pick::databases(&self.ctx), |_, _| NamesKey::Databases, cx),
            cx,
        )
    }

    fn schema_dropdown(&self, cx: &App) -> Div {
        pick::dropdown(
            SharedString::from(format!("{}-schema-pick", self.id)),
            &self.schema,
            120.,
            "Pick a schema",
            self.names_of(
                pick::schemas(&self.ctx, Some(self.database.clone())),
                |db, _| NamesKey::Schemas(db),
                cx,
            ),
            cx,
        )
    }

    fn table_dropdown(&self, cx: &App) -> Option<Div> {
        let table = self.table.as_ref()?;
        Some(pick::dropdown_empty(
            SharedString::from(format!("{}-table-pick", self.id)),
            table,
            150.,
            "Pick a table",
            self.names_of(
                pick::tables(&self.ctx, Some(self.database.clone()), self.schema.clone()),
                NamesKey::Tables,
                cx,
            ),
            "Pick a table",
            cx,
        ))
    }

    /// The box of this side: its connection, then the place in it, or the
    /// file when it is a snapshot.
    pub fn side(&self, title: &'static str, cx: &App) -> Div {
        let side = tool_ui::side(title, self.environment(cx), cx).child(tool_ui::field(
            "Connection",
            pick::select(&self.select),
            cx,
        ));
        match self.snapshot.as_ref().filter(|_| self.is_snapshot(cx)) {
            Some(file) => {
                let target = file.clone();
                side.child(tool_ui::file_field(
                    "Snapshot file",
                    file,
                    tool_ui::browse_button(SharedString::from(format!("{}-browse", self.id)))
                        .on_click(move |_, window, cx| pick_file_into(target.clone(), window, cx)),
                    cx,
                ))
            }
            None => side.children(tool_ui::place_fields(
                self.kind(cx),
                self.database_dropdown(cx),
                self.schema_dropdown(cx),
                self.table_dropdown(cx),
                cx,
            )),
        }
    }
}

/// (server, database) for `config` with `database` typed in a picker (empty:
/// the configured one). For SQLite the server part is empty and the database
/// is the file.
fn config_place(config: &ConnectionConfig, database: &str) -> (String, String) {
    let mut db = database.trim().to_ascii_lowercase();
    if db.is_empty() {
        db = config
            .database
            .clone()
            .unwrap_or_default()
            .to_ascii_lowercase();
    }
    let mut server = config.clone();
    server.database = None;
    (
        format!("{}://{}", config.kind.url_scheme(), server.display_target()),
        db,
    )
}

/// The endpoint of a saved connection or a URL (not the current connection
/// or a snapshot).
fn config_endpoint(id: &EndpointId, cx: &App) -> Result<Endpoint, String> {
    Ok(match id.clone() {
        EndpointId::Saved(id) => {
            let store = Connections::load();
            let config = store
                .get(&id)
                .cloned()
                .ok_or_else(|| "The saved connection no longer exists.".to_string())?;
            Endpoint::Config {
                config: Box::new(config),
                secrets: Some(store.secrets()),
                trust: settings(cx).ssh.trust_new_hosts,
            }
        }
        EndpointId::Url(url) => Endpoint::Config {
            config: Box::new(ConnectionConfig::from_url(&url).map_err(|e| e.to_string())?),
            secrets: None,
            trust: settings(cx).ssh.trust_new_hosts,
        },
        EndpointId::Current | EndpointId::Snapshot => {
            return Err("not another connection".into());
        }
    })
}

/// Which names of another connection a menu lists.
#[derive(Clone, PartialEq, Eq, Hash)]
enum NamesKey {
    Databases,
    Schemas(Option<String>),
    Tables(Option<String>, String),
}

enum Names {
    Loading,
    Ready(Vec<String>),
    Failed,
}

/// Names listed on other connections, loaded once (in the background) per
/// connection, database and schema, so their menus can offer them too.
type NamesCache = Rc<RefCell<HashMap<(String, NamesKey), Names>>>;

fn remote_names(
    cache: &NamesCache,
    endpoint: Endpoint,
    endpoint_key: String,
    key: NamesKey,
    cx: &mut App,
) -> pick::Options {
    let full = (endpoint_key, key.clone());
    match cache.borrow().get(&full) {
        Some(Names::Ready(names)) => return pick::Options::plain(names.clone()),
        Some(Names::Loading) => return pick::Options::Loading,
        Some(Names::Failed) => {
            return pick::Options::Unavailable("Could not list names on that connection".into());
        }
        None => {}
    }
    cache.borrow_mut().insert(full.clone(), Names::Loading);
    let cache = cache.clone();
    cx.spawn(async move |_| {
        let listed = crate::runtime::run(async move {
            let database = match &key {
                NamesKey::Databases => None,
                NamesKey::Schemas(db) | NamesKey::Tables(db, _) => db.clone(),
            };
            let opened = endpoint.open(database).await?;
            Ok(match &key {
                // MySQL has no separate catalogs: its databases are the
                // schemas.
                NamesKey::Databases => match opened.conn.list_databases().await? {
                    names if names.is_empty() => opened.conn.list_schemas().await?,
                    names => names,
                },
                NamesKey::Schemas(_) => opened.conn.list_schemas().await?,
                NamesKey::Tables(_, schema) => opened
                    .conn
                    .list_tables(schema)
                    .await?
                    .into_iter()
                    .map(|t| t.name)
                    .collect(),
            })
        })
        .await;
        let state = match listed {
            Ok(mut names) => {
                if !matches!(full.1, NamesKey::Tables(..)) {
                    names.sort_by_key(|n| pick::is_system_schema(n));
                }
                Names::Ready(names)
            }
            Err(e) => {
                tracing::info!("listing names: {e}");
                Names::Failed
            }
        };
        cache.borrow_mut().insert(full, state);
    })
    .detach();
    pick::Options::Loading
}

/// Database and schema the current connection works in.
pub fn current_defaults(ctx: &ToolContext, cx: &App) -> (Option<String>, String) {
    let db = ctx
        .databases
        .read(cx)
        .default_name()
        .map(str::to_owned)
        .or_else(|| ctx.source.database.clone());
    let meta = ctx.databases.read(cx).default_metadata();
    let schema = meta
        .read(cx)
        .catalog()
        .default_schema
        .clone()
        .unwrap_or_else(|| match ctx.kind() {
            DriverKind::Postgres => "public".into(),
            DriverKind::MySql | DriverKind::MongoDb => db.clone().unwrap_or_default(),
            DriverKind::Sqlite => "main".into(),
            DriverKind::SqlServer => "dbo".into(),
            DriverKind::Redis => "keys".into(),
        });
    (db, schema)
}

/// Native "open file" dialog writing the chosen path into `input`.
pub fn pick_file_into(input: Entity<InputState>, window: &mut Window, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    window
        .spawn(cx, async move |cx| {
            let message = match picked.await {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        let text = path.display().to_string();
                        cx.update(|window, cx| {
                            input.update(cx, |i, cx| i.set_value(text, window, cx));
                        })
                        .ok();
                    }
                    return;
                }
                Ok(Ok(None)) => return,
                Ok(Err(e)) => format!("Cannot open the file dialog ({e}); type the path instead."),
                Err(_) => "Cannot open the file dialog; type the path instead.".into(),
            };
            cx.update(|window, cx| notify(window, cx, message, true))
                .ok();
        })
        .detach();
}

/// Write `contents` to `path` when given, otherwise to a file picked in the
/// native save dialog (named `suggested`).
pub fn save_text(
    path: Option<PathBuf>,
    suggested: &str,
    contents: String,
    window: &mut Window,
    cx: &mut App,
) {
    let picked = match path {
        Some(_) => None,
        None => {
            let dir = dirs::document_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."));
            Some(cx.prompt_for_new_path(&dir, Some(suggested)))
        }
    };
    window
        .spawn(cx, async move |cx| {
            let path = match (path, picked) {
                (Some(p), _) => p,
                (None, Some(picked)) => match picked.await {
                    Ok(Ok(Some(p))) => p,
                    Ok(Ok(None)) => return,
                    Ok(Err(e)) => {
                        let m = format!(
                            "Cannot open the save dialog ({e}); type a path in the File field."
                        );
                        cx.update(|window, cx| notify(window, cx, m, true)).ok();
                        return;
                    }
                    Err(_) => return,
                },
                (None, None) => return,
            };
            let target = path.clone();
            let result = cx
                .background_spawn(async move { std::fs::write(&target, contents) })
                .await;
            let (m, err) = match result {
                Ok(()) => (format!("Saved {}", path.display()), false),
                Err(e) => (format!("Cannot write {}: {e}", path.display()), true),
            };
            cx.update(|window, cx| notify(window, cx, m, err)).ok();
        })
        .detach();
}

pub fn notify(window: &mut Window, cx: &mut App, message: String, error: bool) {
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::component::notification::Notification;
    let note = if error {
        Notification::error(message)
    } else {
        Notification::success(message)
    };
    window.push_notification(note, cx);
}

// ----- progress -------------------------------------------------------------

/// Rows read so far and a cancel flag shared with a running transfer.
#[derive(Clone, Default)]
pub struct Progress {
    pub rows: Arc<AtomicU64>,
    pub cancel: Arc<AtomicBool>,
}

impl Progress {
    pub fn rows(&self) -> u64 {
        self.rows.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// A source that counts rows, can be cancelled, and optionally keeps only
/// some columns (`pick[i]` = index of the source column for output column `i`).
pub struct Tracked<S> {
    pub inner: S,
    pub progress: Progress,
    pub pick: Option<Vec<usize>>,
}

#[async_trait]
impl<S: RowSource> RowSource for Tracked<S> {
    async fn columns(&mut self) -> rowlens_core::Result<Vec<Column>> {
        let columns = self.inner.columns().await?;
        Ok(match &self.pick {
            Some(pick) => pick
                .iter()
                .filter_map(|&i| columns.get(i).cloned())
                .collect(),
            None => columns,
        })
    }

    async fn next_batch(&mut self, max_rows: usize) -> rowlens_core::Result<Vec<Row>> {
        if self.progress.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let mut rows = self.inner.next_batch(max_rows).await?;
        if let Some(pick) = &self.pick {
            rows = rows
                .into_iter()
                .map(|r| {
                    pick.iter()
                        .map(|&i| r.get(i).cloned().unwrap_or(rowlens_core::Value::Null))
                        .collect()
                })
                .collect();
        }
        self.progress
            .rows
            .fetch_add(rows.len() as u64, Ordering::Relaxed);
        Ok(rows)
    }
}

/// Tab separated file source (one record per line, no quoting).
pub struct TsvSource {
    lines: std::io::Lines<std::io::BufReader<std::fs::File>>,
    columns: Vec<Column>,
}

impl TsvSource {
    pub fn open(path: &std::path::Path) -> rowlens_core::Result<Self> {
        use std::io::BufRead as _;
        let file = std::fs::File::open(path)
            .map_err(|e| Error::Config(format!("{}: {e}", path.display())))?;
        let mut lines = std::io::BufReader::new(file).lines();
        let header = match lines.next() {
            Some(l) => l.map_err(|e| Error::Config(e.to_string()))?,
            None => String::new(),
        };
        let columns = header
            .trim_end_matches('\r')
            .split('\t')
            .filter(|_| !header.is_empty())
            .map(|h| Column {
                name: super::logic::normalize_name(h),
                type_name: "text".into(),
            })
            .collect();
        Ok(Self { lines, columns })
    }
}

#[async_trait]
impl RowSource for TsvSource {
    async fn columns(&mut self) -> rowlens_core::Result<Vec<Column>> {
        Ok(self.columns.clone())
    }

    async fn next_batch(&mut self, max_rows: usize) -> rowlens_core::Result<Vec<Row>> {
        let mut rows = Vec::new();
        while rows.len() < max_rows.max(1) {
            let Some(line) = self.lines.next() else { break };
            let line = line.map_err(|e| Error::Config(e.to_string()))?;
            if line.trim().is_empty() {
                continue;
            }
            let row = super::logic::split_tsv(&line);
            if row.len() != self.columns.len() {
                return Err(Error::Config(format!(
                    "a line has {} fields, expected {}",
                    row.len(),
                    self.columns.len()
                )));
            }
            rows.push(row);
        }
        Ok(rows)
    }
}

// ----- grids ----------------------------------------------------------------

/// Rows shown at most in a result grid.
pub const GRID_LIMIT: usize = 300;

/// A simple scrollable grid of `rows`; `marks(row, col)` highlights a cell,
/// `labels` puts a short tag in front of each row.
pub fn grid(
    id: impl Into<ElementId>,
    columns: &[String],
    rows: &[(Option<&'static str>, &Row, Vec<bool>)],
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let col_w = px(140.);
    let has_tags = rows.iter().any(|(t, _, _)| t.is_some());
    let header = h_flex()
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.border)
        .when(has_tags, |this| this.child(div().w(px(44.)).flex_none()))
        .children(columns.iter().map(|c| {
            div()
                .w(col_w)
                .flex_none()
                .px_1()
                .text_xs()
                .font_semibold()
                .truncate()
                .child(c.clone())
        }));
    let body = rows.iter().take(GRID_LIMIT).map(|(tag, row, marks)| {
        h_flex()
            .border_b_1()
            .border_color(theme.border)
            .when(has_tags, |this| {
                this.child(
                    div()
                        .w(px(44.))
                        .flex_none()
                        .px_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tag.unwrap_or("")),
                )
            })
            .children(row.iter().enumerate().map(|(i, v)| {
                let marked = marks.get(i).copied().unwrap_or(false);
                div()
                    .w(col_w)
                    .flex_none()
                    .px_1()
                    .text_xs()
                    .truncate()
                    .when(v.is_null(), |d| d.text_color(theme.muted_foreground))
                    .when(marked, |d| d.bg(theme.warning.opacity(0.35)))
                    .child(v.display().into_owned())
            }))
    });
    let more = rows.len().saturating_sub(GRID_LIMIT);
    // The content is as wide as its columns, so wide files scroll sideways
    // instead of being cut at the pane's edge.
    let width = col_w * columns.len() as f32 + if has_tags { px(44.) } else { px(0.) };
    div().id(id.into()).size_full().overflow_scroll().child(
        v_flex()
            .min_w(width)
            .font_family(theme.mono_font_family.clone())
            .child(header)
            .children(body)
            .when(more > 0, |this| {
                this.child(
                    div()
                        .p_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "… {} not shown",
                            crate::results::plural(more, "more row")
                        )),
                )
            }),
    )
}
