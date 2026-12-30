//! Left panel: multi-connection and multi-database tree with Rowlens
//! environment badges and inline connection actions.
//!
//! Top-level items are saved (and ad-hoc) connections, optionally grouped by
//! `ConnectionConfig::group`. Connected entries expand lazily into
//! `Database → Schema → Object group → Object → Columns`.
//!
//! A schema's objects are fetched the first time it is expanded (or when a
//! schema is revealed for the active console). Only expanded nodes get real
//! children, so huge servers stay cheap to rebuild.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tree::{TreeEvent, TreeItem, TreeState, tree};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::DriverKind;
use rowlens_meta::Partitioning;
use rowlens_sql::TableMeta;

use crate::connections::{environment_color, environment_tag};
use crate::icons;
use crate::metadata::{MetaStatus, Metadata, ObjectsState};
use crate::objects::{
    DmlKind, ObjectAction, ObjectKind, ObjectRef, catalog_table, dml_sql, group_objects,
};
use crate::pointer::PointerExt as _;
use crate::slots::{ExplorerSlot, ExplorerSlotState};

/// Separates the parts of a tree item id (never appears in identifiers we show).
const SEP: char = '\u{1f}';

pub enum ExplorerEvent {
    /// The user double-clicked a table or view.
    OpenTable {
        conn_id: String,
        database: Option<String>,
        schema: String,
        table: String,
    },
    /// The user clicked a table or view: switch to its tab when one is
    /// already open (nothing is opened otherwise).
    ShowTable {
        conn_id: String,
        database: Option<String>,
        schema: String,
        table: String,
    },
    /// The user double-clicked a partition of `table`.
    OpenPartition {
        conn_id: String,
        database: Option<String>,
        schema: String,
        table: String,
        partition: String,
    },
    /// A context-menu action on a database object.
    Object {
        conn_id: String,
        action: ObjectAction,
    },
    /// Connect to a saved or ad-hoc connection.
    Connect(String),
    /// Focus a connected source in the workspace.
    SelectConnection(String),
    /// Disconnect an active connection.
    Disconnect(String),
    /// Open Connection Manager at this connection.
    EditConnection(String),
    /// Toggle `show_all_databases` on a PostgreSQL connection.
    ToggleShowAll(String),
    /// Open a new console bound to this connection (and optional database).
    NewConsole {
        conn_id: String,
        database: Option<String>,
    },
    /// Open Connection Manager to add a connection.
    ManageConnections,
    /// Import connections from another tool.
    ImportConnections,
    /// Read the connection file again after it could not be read.
    ReloadConnections,
    /// Show the connection file in the file manager.
    ShowConnectionsFile,
}

/// Schemas a table search does not load on its own.
const SYSTEM_SCHEMAS: [&str; 4] = [
    "pg_catalog",
    "information_schema",
    "mysql",
    "performance_schema",
];

/// A schema to load after a rebuild (and whether to introspect it too).
type Reload = (Entity<Metadata>, String, bool);

pub(crate) fn is_system_schema(name: &str) -> bool {
    SYSTEM_SCHEMAS.contains(&name) || name.starts_with("pg_toast") || name.starts_with("pg_temp")
}

/// What the search box matches. `schema.table` matches the two parts
/// separately; anything else matches connection, database, schema and table names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Matcher {
    query: String,
    /// `(schema part, table part)` of a dotted query.
    dotted: Option<(String, String)>,
}

impl Matcher {
    fn new(text: &str) -> Self {
        let query = text.trim().to_lowercase();
        let dotted = query
            .rsplit_once('.')
            .map(|(s, t)| (s.trim().to_owned(), t.trim().to_owned()));
        Self { query, dotted }
    }

    fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    /// A connection, database or schema name (never matched by a dotted query).
    fn container(&self, name: &str) -> bool {
        self.dotted.is_none() && crate::tools::contains_ci(name, &self.query)
    }

    /// The part of a row's name to highlight while searching (`tag` is the
    /// row's node tag).
    fn highlight(&self, tag: &str, text: &str) -> Option<Range<usize>> {
        let needle = match (&self.dotted, tag) {
            (Some((_, t)), "t" | "v" | "m") => t.as_str(),
            (Some((s, _)), "s") => s.as_str(),
            (Some(_), _) => return None,
            (None, "C" | "d" | "x" | "X" | "s" | "t" | "v" | "m") => self.query.as_str(),
            (None, _) => return None,
        };
        match_range(text, needle)
    }

    fn table(&self, schema: &str, table: &str) -> bool {
        match &self.dotted {
            Some((s, t)) => {
                crate::tools::contains_ci(schema, s.as_str())
                    && crate::tools::contains_ci(table, t.as_str())
            }
            None => crate::tools::contains_ci(table, &self.query),
        }
    }
}

/// Where `needle_lower` (already lower-case) first occurs in `text`, ignoring
/// case. `None` when it does not, or when lower-casing would move byte offsets.
fn match_range(text: &str, needle_lower: &str) -> Option<Range<usize>> {
    if needle_lower.is_empty() || needle_lower.len() > text.len() {
        return None;
    }
    let start = if text.is_ascii() && needle_lower.is_ascii() {
        let (h, n) = (text.as_bytes(), needle_lower.as_bytes());
        h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))?
    } else {
        let lower = text.to_lowercase();
        if lower.len() != text.len() {
            return None;
        }
        let i = lower.find(needle_lower)?;
        (text.is_char_boundary(i) && text.is_char_boundary(i + needle_lower.len())).then_some(i)?
    };
    Some(start..start + needle_lower.len())
}

/// What Enter in the search box acts on: the first match in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Hit {
    Table {
        conn_id: String,
        database: Option<String>,
        schema: String,
        table: String,
    },
    Database {
        conn_id: String,
        database: String,
    },
    Connection(String),
}

/// How many rows a search found: tables and views, databases, and
/// connections matched by name.
fn count_hits(items: &[TreeItem]) -> usize {
    items
        .iter()
        .map(|item| {
            let own = match item.id.split(SEP).next() {
                Some("t" | "v" | "m" | "x" | "X") => 1,
                Some("C") if item.children.is_empty() => 1,
                _ => 0,
            };
            own + count_hits(&item.children)
        })
        .sum()
}

fn collect_ids(items: &[TreeItem], out: &mut HashSet<String>) {
    for item in items {
        out.insert(item.id.to_string());
        collect_ids(&item.children, out);
    }
}

/// The first match in the tree and the id of its row.
fn first_hit(items: &[TreeItem]) -> Option<(Hit, SharedString)> {
    for item in items {
        let parts: Vec<&str> = item.id.split(SEP).collect();
        let hit = match parts.as_slice() {
            ["t" | "v" | "m", conn_id, db, schema, table] => Some(Hit::Table {
                conn_id: (*conn_id).to_string(),
                database: (!db.is_empty()).then(|| (*db).to_string()),
                schema: (*schema).to_string(),
                table: (*table).to_string(),
            }),
            ["x", conn_id, name] | ["X", conn_id, name] => Some(Hit::Database {
                conn_id: (*conn_id).to_string(),
                database: (*name).to_string(),
            }),
            ["C", conn_id] if item.children.is_empty() => {
                Some(Hit::Connection((*conn_id).to_string()))
            }
            _ => None,
        };
        if let Some(hit) = hit {
            return Some((hit, item.id.clone()));
        }
        if let Some(hit) = first_hit(&item.children) {
            return Some(hit);
        }
    }
    None
}

pub struct Explorer {
    tree: Entity<TreeState>,
    slots: Vec<ExplorerSlot>,
    active_conn: Option<String>,
    /// Ids of expanded folder, connection, database, schema, group and table nodes.
    expanded: HashSet<String>,
    /// Schemas opened at least once (their Tables group starts open).
    opened_schemas: HashSet<String>,
    /// `(conn_id, key)` whose default schema was opened once.
    auto_opened: HashSet<String>,
    /// Connections whose default database was expanded once after connecting.
    auto_expanded: HashSet<String>,
    /// Ids of every row the last rebuild produced, and the ones among them that
    /// were not there before: those fade in (`fresh_gen` keys that animation).
    seen_rows: HashSet<String>,
    fresh_rows: HashSet<String>,
    fresh_gen: u64,
    /// Per connection: how many times its state dot changed what it shows, so
    /// the dot fades in again after a reconnect.
    dot_state: HashMap<String, (u8, u64)>,
    /// Metadata caches being observed, by `(conn_id, db_key)`.
    watched: HashMap<(String, String), Subscription>,
    /// `Databases` entities being observed, by `conn_id`.
    watched_dbs: HashMap<String, Subscription>,
    search: Entity<InputState>,
    /// The database of the active console (`None`: the connection's default).
    active_db: Option<String>,
    /// `schema.table` of the active console, if any.
    active_table: Option<String>,
    /// Per-connection database visibility filter (absent = show all).
    visible_dbs: HashMap<String, HashSet<String>>,
    /// What Enter in the search box opens, and the id of its row.
    hit: Option<Hit>,
    hit_id: Option<SharedString>,
    /// Rows the current search found.
    match_count: usize,
    /// Why the saved connections could not be read, if they could not.
    load_error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ExplorerEvent> for Explorer {}

/// Whether a node id is a table, view or materialized view row.
fn is_relation_id(id: &str) -> bool {
    matches!(id.chars().next(), Some('t' | 'v' | 'm' | 'a')) && id.chars().nth(1) == Some(SEP)
}

/// `tag␟part␟part…`
fn node_id(tag: char, parts: &[&str]) -> String {
    let mut id = tag.to_string();
    for p in parts {
        id.push(SEP);
        id.push_str(p);
    }
    id
}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| TreeState::new(cx));
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(concat!(
                "Search… (",
                crate::primary_label!("K"),
                ")"
            ))
        });
        let subscriptions = vec![
            crate::live_input::on_text_change(&search, window, cx, |this, input, _, cx| {
                this.rebuild(cx);
                if input.read(cx).value().trim().is_empty() {
                    this.scroll_to_active_db(cx);
                }
            }),
            cx.subscribe_in(
                &search,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.open_hit(window, cx)
                    }
                },
            ),
            cx.subscribe_in(&tree, window, |this, _, event, _, cx| match event {
                // A click on a table row must not toggle its columns: only the
                // row's arrow does (it calls `set_expanded` itself).
                TreeEvent::Expanded(id) | TreeEvent::Collapsed(id) if is_relation_id(id) => {
                    this.rebuild(cx)
                }
                TreeEvent::Expanded(id) => this.set_expanded(id, true, cx),
                TreeEvent::Collapsed(id) => this.set_expanded(id, false, cx),
            }),
        ];
        Self {
            tree,
            slots: Vec::new(),
            active_conn: None,
            expanded: HashSet::new(),
            opened_schemas: HashSet::new(),
            auto_opened: HashSet::new(),
            auto_expanded: HashSet::new(),
            seen_rows: HashSet::new(),
            fresh_rows: HashSet::new(),
            fresh_gen: 0,
            dot_state: HashMap::new(),
            watched: HashMap::new(),
            watched_dbs: HashMap::new(),
            search,
            active_db: None,
            active_table: None,
            visible_dbs: HashMap::new(),
            hit: None,
            hit_id: None,
            match_count: 0,
            load_error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Say that the saved connections could not be read (`None`: they were).
    pub fn set_load_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.load_error = error.map(Into::into);
        cx.notify();
    }

    /// Replace the list of connection slots and active connection from the workspace.
    pub fn set_slots(
        &mut self,
        slots: Vec<ExplorerSlot>,
        active_conn: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut alive = HashSet::new();
        for slot in &slots {
            alive.insert(slot.id.clone());
            if !self.watched_dbs.contains_key(&slot.id) {
                let sub = cx.observe(&slot.databases, |this, _, cx| {
                    this.rebuild(cx);
                });
                self.watched_dbs.insert(slot.id.clone(), sub);
            }
            if !slot.is_connected() {
                self.auto_expanded.remove(&slot.id);
                self.watched.retain(|(c, _), _| c != &slot.id);
            }
        }
        self.watched_dbs.retain(|c, _| alive.contains(c));
        self.watched.retain(|(c, _), _| alive.contains(c));
        for slot in &slots {
            let kind = match slot.state {
                ExplorerSlotState::Connected { .. } => 1,
                ExplorerSlotState::Failed(_) => 2,
                _ => 0,
            };
            let entry = self.dot_state.entry(slot.id.clone()).or_insert((kind, 0));
            if entry.0 != kind {
                *entry = (kind, entry.1 + 1);
            }
        }
        self.dot_state.retain(|c, _| alive.contains(c));
        self.slots = slots;
        if self.active_conn != active_conn {
            self.active_conn = active_conn;
        }
        self.rebuild(cx);
    }

    /// Forget expanded nodes and observed caches for one connection (on disconnect).
    pub fn reset_connection(&mut self, conn_id: &str, cx: &mut Context<Self>) {
        let prefix = format!("{SEP}{conn_id}");
        self.expanded.retain(|id| !id.contains(&prefix));
        self.opened_schemas.retain(|id| !id.contains(&prefix));
        self.auto_opened.retain(|k| !k.starts_with(conn_id));
        self.auto_expanded.remove(conn_id);
        self.watched.retain(|(c, _), _| c != conn_id);
        self.rebuild(cx);
    }

    /// A connection got a new id (an open, unsaved connection was saved):
    /// keep its expanded nodes, so the tree looks the same afterwards.
    pub fn rename_connection(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        let (from, to) = (format!("{SEP}{old}"), format!("{SEP}{new}"));
        let rename = |set: &mut HashSet<String>| {
            *set = set
                .drain()
                .map(|id| {
                    if id.contains(&from) {
                        id.replace(&from, &to)
                    } else {
                        id
                    }
                })
                .collect();
        };
        rename(&mut self.expanded);
        rename(&mut self.opened_schemas);
        self.auto_opened = self
            .auto_opened
            .drain()
            .map(|k| match k.strip_prefix(old) {
                Some(rest) => format!("{new}{rest}"),
                None => k,
            })
            .collect();
        if self.auto_expanded.remove(old) {
            self.auto_expanded.insert(new.to_owned());
        }
        // Observers are made again for the new id on the next rebuild.
        // The saved id may already watch the empty placeholder slot.
        self.watched.retain(|(c, _), _| c != old && c != new);
        self.watched_dbs.remove(old);
        self.watched_dbs.remove(new);
        if self.active_conn.as_deref() == Some(old) {
            self.active_conn = Some(new.to_owned());
        }
        self.rebuild(cx);
    }

    /// Follow the active console's connection, database and table.
    pub fn follow_console(
        &mut self,
        conn_id: Option<String>,
        database: Option<String>,
        table: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if conn_id == self.active_conn && database == self.active_db && table == self.active_table {
            return;
        }
        self.active_conn = conn_id;
        self.active_db = database;
        self.active_table = table;
        if self.active_table.is_some() {
            self.locate_active(cx);
        } else {
            self.rebuild(cx);
        }
    }

    /// Expand the tree path to the currently active connection, database and table.
    pub fn locate_active(&mut self, cx: &mut Context<Self>) {
        let Some(conn_id) = self.active_conn.clone() else {
            return;
        };
        let Some(slot) = self.slot(&conn_id).cloned() else {
            return;
        };
        if !slot.is_connected() {
            return;
        }
        self.expanded.insert(node_id('C', &[&conn_id]));
        let multi = slot.databases.read(cx).multi();
        let db = self.active_db.clone();
        if multi && let Some(db) = &db {
            if let Some(keep) = self.visible_dbs.get_mut(&conn_id) {
                keep.insert(db.clone());
            }
            self.expanded.insert(node_id('d', &[&conn_id, db]));
        }
        let mut reveal: Vec<SharedString> = Vec::new();
        if let Some(table) = self.active_table.clone()
            && let Some((schema, name)) = table.split_once('.')
        {
            let db_key = if multi {
                db.as_deref().unwrap_or("")
            } else {
                ""
            };
            self.open_schema(&conn_id, db_key, schema);
            // The group may have been collapsed by hand.
            for kind in [
                ObjectKind::Table,
                ObjectKind::View,
                ObjectKind::MaterializedView,
            ] {
                let gid = node_id('g', &[&conn_id, db_key, schema, kind.key()]);
                if kind == ObjectKind::Table || self.expanded.contains(&gid) {
                    self.expanded.insert(gid);
                }
            }
            reveal = ['t', 'v', 'm']
                .iter()
                .map(|tag| node_id(*tag, &[&conn_id, db_key, schema, name]).into())
                .collect();
        }
        self.rebuild(cx);
        // Bring the table's row into view (the tree is virtualised).
        self.tree.update(cx, |tree, _| {
            if let Some(ix) = reveal.iter().find_map(|id| tree.index_of(id)) {
                tree.scroll_to_item(ix, gpui::ScrollStrategy::Center);
            }
        });
    }

    fn is_db_visible(&self, conn_id: &str, db: &str) -> bool {
        match self.visible_dbs.get(conn_id) {
            Some(keep) => keep.contains(db),
            None => true,
        }
    }

    fn toggle_db_visible(
        &mut self,
        conn_id: &str,
        db: &str,
        all_names: &[String],
        cx: &mut Context<Self>,
    ) {
        let keep = self
            .visible_dbs
            .entry(conn_id.to_owned())
            .or_insert_with(|| all_names.iter().cloned().collect());
        if keep.contains(db) {
            if keep.len() > 1 {
                keep.remove(db);
            }
        } else {
            keep.insert(db.to_owned());
        }
        if keep.len() >= all_names.len() {
            self.visible_dbs.remove(conn_id);
        }
        self.rebuild(cx);
    }

    fn show_all_dbs(&mut self, conn_id: &str, cx: &mut Context<Self>) {
        if self.visible_dbs.remove(conn_id).is_some() {
            self.rebuild(cx);
        }
    }

    fn is_active_node(&self, tag: &str, parts: &[&str]) -> bool {
        let Some(active_conn) = self.active_conn.as_deref() else {
            return false;
        };
        match (tag, parts) {
            ("d" | "x", ["d" | "x", conn_id, db]) => {
                *conn_id == active_conn && self.active_db.as_deref() == Some(*db)
            }
            // A MySQL database is a schema node of the default session.
            ("s", ["s", conn_id, "", name]) | ("X", ["X", conn_id, name]) => {
                *conn_id == active_conn
                    && self.active_table.is_none()
                    && self.active_db.as_deref() == Some(*name)
            }
            ("t" | "v" | "m", ["t" | "v" | "m", conn_id, db, schema, table]) => {
                if *conn_id != active_conn {
                    return false;
                }
                let db_ok = db.is_empty()
                    || self.active_db.is_none()
                    || self.active_db.as_deref() == Some(*db);
                db_ok
                    && self
                        .active_table
                        .as_deref()
                        .is_some_and(|t| t == format!("{schema}.{table}"))
            }
            _ => false,
        }
    }

    fn slot(&self, conn_id: &str) -> Option<&ExplorerSlot> {
        self.slots.iter().find(|s| s.id == conn_id)
    }

    fn active_slot(&self) -> Option<&ExplorerSlot> {
        self.active_conn
            .as_deref()
            .and_then(|id| self.slot(id))
            .or_else(|| self.slots.iter().find(|s| s.is_connected()))
    }

    /// The database the active console of `conn_id` works in (`None`: the
    /// connection's default, or `conn_id` is not the active connection).
    pub fn working_db(&self, conn_id: &str) -> Option<String> {
        (self.active_conn.as_deref() == Some(conn_id))
            .then(|| self.active_db.clone())
            .flatten()
    }

    /// Move the keyboard to the search box (the shortcut from anywhere).
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Make `database` of `conn_id` the active one, like a table: expand it,
    /// list it even when the database filter hides it and highlight it. The
    /// search text stays, and the database stays active once it is cleared.
    fn reveal_database(&mut self, conn_id: String, database: String, cx: &mut Context<Self>) {
        self.active_conn = Some(conn_id.clone());
        self.active_db = Some(database.clone());
        self.active_table = None;
        if let Some(keep) = self.visible_dbs.get_mut(&conn_id) {
            keep.insert(database.clone());
        }
        let multi = self
            .slot(&conn_id)
            .is_some_and(|s| s.databases.read(cx).multi());
        self.expanded.insert(node_id('C', &[&conn_id]));
        if multi {
            self.expanded.insert(node_id('d', &[&conn_id, &database]));
            self.metadata(&conn_id, &database, cx);
        } else {
            self.expanded
                .insert(node_id('s', &[&conn_id, "", &database]));
        }
        cx.emit(ExplorerEvent::SelectConnection(conn_id));
        self.rebuild(cx);
        // With a search the tree is redrawn when it is cleared, and scrolls
        // then; without one the database may be off-screen now.
        if self.search.read(cx).value().trim().is_empty() {
            self.scroll_to_active_db(cx);
        }
    }

    /// Scroll the tree to the active database (after the search is cleared,
    /// or once it is revealed).
    fn scroll_to_active_db(&mut self, cx: &mut Context<Self>) {
        let (Some(conn_id), Some(db)) = (self.active_conn.clone(), self.active_db.clone()) else {
            return;
        };
        let multi = self
            .slot(&conn_id)
            .is_some_and(|s| s.databases.read(cx).multi());
        let id = if multi {
            node_id('d', &[&conn_id, &db])
        } else {
            node_id('s', &[&conn_id, "", &db])
        };
        self.tree.update(cx, |tree, _| {
            if let Some(ix) = tree.index_of(&SharedString::from(id)) {
                tree.scroll_to_item(ix, gpui::ScrollStrategy::Center);
            }
        });
    }

    /// Enter in the search box: open the first table found, reveal a database,
    /// or connect to a matching connection.
    fn open_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.hit.clone() {
            Some(Hit::Table {
                conn_id,
                database,
                schema,
                table,
            }) => self.open_table(conn_id, database, schema, table, window, cx),
            Some(Hit::Database { conn_id, database }) => {
                self.reveal_database(conn_id, database, cx)
            }
            Some(Hit::Connection(conn_id)) => cx.emit(ExplorerEvent::Connect(conn_id)),
            None => {}
        }
    }

    fn open_table(
        &mut self,
        conn_id: String,
        database: Option<String>,
        schema: String,
        table: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.emit(ExplorerEvent::OpenTable {
            conn_id,
            database,
            schema,
            table,
        });
    }

    /// The cache of `db` ("" = default) on `conn_id`, opening its session if needed.
    fn metadata(
        &mut self,
        conn_id: &str,
        db: &str,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Metadata>> {
        let databases = self.slot(conn_id)?.databases.clone();
        let database = (!db.is_empty()).then_some(db);
        let meta = databases.update(cx, |d, cx| d.metadata(database, cx));
        self.watch(conn_id, db, &meta, cx);
        Some(meta)
    }

    fn watch(&mut self, conn_id: &str, db: &str, meta: &Entity<Metadata>, cx: &mut Context<Self>) {
        let key = (conn_id.to_owned(), db.to_owned());
        self.watched
            .entry(key)
            .or_insert_with(|| cx.observe(meta, |this, _, cx| this.rebuild(cx)));
    }

    fn set_expanded(&mut self, id: &str, expanded: bool, cx: &mut Context<Self>) {
        if expanded {
            self.expanded.insert(id.to_owned());
        } else {
            self.expanded.remove(id);
        }
        let parts: Vec<&str> = id.split(SEP).collect();
        if expanded {
            match parts.as_slice() {
                ["d", conn_id, db] => {
                    self.metadata(conn_id, db, cx);
                }
                ["s", conn_id, db, schema] => {
                    self.open_schema(conn_id, db, schema);
                    let schema = (*schema).to_owned();
                    if let Some(meta) = self.metadata(conn_id, db, cx) {
                        meta.update(cx, |m, cx| {
                            m.ensure_schema(&schema, cx);
                            m.ensure_objects(&schema, cx);
                        });
                    }
                }
                _ => {}
            }
        }
        self.rebuild(cx);
    }

    /// Mark a schema node open (its Tables group starts open the first time).
    fn open_schema(&mut self, conn_id: &str, db: &str, schema: &str) {
        let id = node_id('s', &[conn_id, db, schema]);
        if self.opened_schemas.insert(id.clone()) {
            self.expanded.insert(node_id(
                'g',
                &[conn_id, db, schema, ObjectKind::Table.key()],
            ));
        }
        self.expanded.insert(id);
    }

    /// Animation key of row `id` while it is new, `None` otherwise.
    fn dot_gen(&self, conn_id: &str) -> u64 {
        self.dot_state.get(conn_id).map_or(0, |s| s.1)
    }

    fn reveal_key(&self, id: &str) -> Option<SharedString> {
        self.fresh_rows
            .contains(id)
            .then(|| SharedString::from(format!("reveal-{}-{id}", self.fresh_gen)))
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let m = Matcher::new(&self.search.read(cx).value());
        let searching = !m.is_empty();
        let mut reload: Vec<Reload> = Vec::new();
        let slots = self.slots.clone();

        let mut ungrouped: Vec<TreeItem> = Vec::new();
        let mut grouped: BTreeMap<String, Vec<TreeItem>> = BTreeMap::new();

        for slot in &slots {
            let Some(item) = self.build_connection_item(slot, &m, &mut reload, cx) else {
                continue;
            };
            let folder = slot
                .config
                .group
                .as_deref()
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_owned);
            match folder {
                Some(group) => grouped.entry(group).or_default().push(item),
                None => ungrouped.push(item),
            }
        }

        // Only user-defined folders; the environment is a badge on each row.
        let groups: Vec<(String, Vec<TreeItem>)> = grouped.into_iter().collect();

        let mut items = Vec::new();
        for (group, children) in groups {
            let gid = node_id('F', &[&group]);
            // Groups default to open unless explicitly collapsed.
            let open =
                searching || self.expanded.contains(&gid) || !self.auto_opened.contains(&gid);
            if open {
                self.expanded.insert(gid.clone());
                self.auto_opened.insert(gid.clone());
            }
            items.push(TreeItem::new(gid, group).expanded(open).children(children));
        }
        items.extend(ungrouped);

        if searching && items.is_empty() {
            let text = format!("Nothing matches “{}”", m.query);
            items.push(TreeItem::new(node_id('n', &["search"]), text).disabled(true));
        }
        let (hit, hit_id) = match first_hit(&items).filter(|_| searching) {
            Some((hit, id)) => (Some(hit), Some(id)),
            None => (None, None),
        };
        self.hit = hit;
        self.hit_id = hit_id;
        self.match_count = if searching { count_hits(&items) } else { 0 };
        let mut ids = HashSet::new();
        collect_ids(&items, &mut ids);
        // The first build is not an "appearance"; later ones fade in what is new.
        if !self.seen_rows.is_empty() {
            let fresh: HashSet<String> = ids.difference(&self.seen_rows).cloned().collect();
            if !fresh.is_empty() {
                self.fresh_gen += 1;
                self.fresh_rows = fresh;
            }
        }
        self.seen_rows = ids;
        self.tree.update(cx, |tree, cx| tree.set_items(items, cx));
        for (meta, schema, objects) in reload {
            meta.update(cx, |m, cx| {
                m.ensure_schema(&schema, cx);
                if objects {
                    m.ensure_objects(&schema, cx);
                }
            });
        }
        cx.notify();
    }

    fn build_connection_item(
        &mut self,
        slot: &ExplorerSlot,
        m: &Matcher,
        reload: &mut Vec<Reload>,
        cx: &mut Context<Self>,
    ) -> Option<TreeItem> {
        let conn_id = &slot.id;
        let cid = node_id('C', &[conn_id]);
        let label = slot.config.display_name();
        let searching = !m.is_empty();

        if !slot.is_connected() {
            if searching && !m.container(&label) {
                return None;
            }
            return Some(TreeItem::new(cid, label));
        }

        if self.auto_expanded.insert(conn_id.clone()) {
            self.expanded.insert(cid.clone());
        }
        let open = searching || self.expanded.contains(&cid);
        let children = if !open {
            vec![TreeItem::new(node_id('p', &[conn_id]), "…").disabled(true)]
        } else {
            self.build_connection_children(slot, m, reload, cx)
        };

        if searching && children.is_empty() && !m.container(&label) {
            return None;
        }

        Some(TreeItem::new(cid, label).expanded(open).children(children))
    }

    fn build_connection_children(
        &mut self,
        slot: &ExplorerSlot,
        m: &Matcher,
        reload: &mut Vec<Reload>,
        cx: &mut Context<Self>,
    ) -> Vec<TreeItem> {
        let conn_id = &slot.id;
        let searching = !m.is_empty();
        let (multi, single, names, default, kind) = {
            let d = slot.databases.read(cx);
            (
                d.multi(),
                !d.switchable(),
                d.names().to_vec(),
                d.default_name().map(str::to_owned),
                d.kind(),
            )
        };
        let Some(driver) = kind else {
            return Vec::new();
        };
        let mut items = Vec::new();

        match multi {
            // Every database of a PostgreSQL server.
            true => {
                if names.is_empty() {
                    return vec![
                        TreeItem::new(node_id('l', &[conn_id]), "Loading databases…")
                            .disabled(true),
                    ];
                }
                let default_db_key = format!("db-auto:{conn_id}");
                if let Some(default) = &default
                    && self.auto_opened.insert(default_db_key)
                {
                    self.expanded.insert(node_id('d', &[conn_id, default]));
                }
                for name in &names {
                    if !searching && !self.is_db_visible(conn_id, name) {
                        continue;
                    }
                    let id = node_id('d', &[conn_id, name]);
                    let label = if Some(name) == default.as_ref() {
                        format!("{name}  (default)")
                    } else {
                        name.clone()
                    };
                    if searching {
                        let found = match slot.databases.read(cx).existing(Some(name)) {
                            Some(meta) => self.schema_nodes(
                                conn_id, driver, name, &meta, None, m, false, reload, cx,
                            ),
                            None => Vec::new(),
                        };
                        if !found.is_empty() {
                            items.push(TreeItem::new(id, label).expanded(true).children(found));
                        } else if m.container(name) {
                            items.push(TreeItem::new(node_id('x', &[conn_id, name]), label));
                        }
                        continue;
                    }
                    let open = self.expanded.contains(&id);
                    let children = if !open {
                        vec![TreeItem::new(node_id('p', &[conn_id, name]), "…").disabled(true)]
                    } else if let Some(meta) = self.metadata(conn_id, name, cx) {
                        self.schema_nodes(conn_id, driver, name, &meta, None, m, false, reload, cx)
                    } else {
                        Vec::new()
                    };
                    items.push(TreeItem::new(id, label).expanded(open).children(children));
                }
                let hidden = names
                    .iter()
                    .filter(|n| !self.is_db_visible(conn_id, n))
                    .count();
                if hidden > 0 && !searching {
                    items.push(TreeItem::new(
                        node_id('H', &[conn_id]),
                        format!("{hidden} hidden — Show all"),
                    ));
                }
            }
            // One database (its schemas), or every MySQL database.
            false => {
                let meta = slot.databases.read(cx).default_metadata();
                self.watch(conn_id, "", &meta, cx);
                items = self.schema_nodes(conn_id, driver, "", &meta, None, m, single, reload, cx);
            }
        }
        items
    }

    fn table_nodes(
        &self,
        conn_id: &str,
        db: &str,
        schema: &str,
        tables: &[TableMeta],
        m: &Matcher,
    ) -> Vec<TreeItem> {
        tables
            .iter()
            .filter(|t| m.is_empty() || m.table(schema, &t.name))
            .map(|t| self.table_node(conn_id, db, schema, t, if t.view { 'v' } else { 't' }, None))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn schema_nodes(
        &self,
        conn_id: &str,
        driver: DriverKind,
        db: &str,
        meta: &Entity<Metadata>,
        only: Option<&str>,
        m: &Matcher,
        load: bool,
        reload: &mut Vec<Reload>,
        cx: &App,
    ) -> Vec<TreeItem> {
        let meta_state = meta.read(cx);
        let placeholder = |id: String| vec![TreeItem::new(id, "…").disabled(true)];
        let searching = !m.is_empty();
        match &meta_state.status {
            MetaStatus::Disconnected => return Vec::new(),
            MetaStatus::Loading if meta_state.catalog().schemas.is_empty() => {
                if searching && !load {
                    return Vec::new();
                }
                return vec![
                    TreeItem::new(node_id('l', &[conn_id, db]), "Loading…").disabled(true),
                ];
            }
            MetaStatus::Failed(_) if db.is_empty() || searching => return Vec::new(),
            MetaStatus::Failed(e) => {
                return vec![
                    TreeItem::new(node_id('e', &[conn_id, db]), format!("Error: {e}"))
                        .disabled(true),
                ];
            }
            _ => {}
        }
        let catalog = meta_state.catalog();
        let mut items = Vec::new();
        for schema in &catalog.schemas {
            let s = schema.name.as_str();
            if only.is_some_and(|o| o != s) {
                continue;
            }
            if only.is_none() && is_system_schema(s) {
                continue;
            }
            let schema_id = node_id('s', &[conn_id, db, s]);
            let expanded = self.expanded.contains(&schema_id) || only.is_some();
            let name_hit = searching && only.is_none() && m.container(s);
            let search_tables = searching && !name_hit;
            let wanted = expanded || (search_tables && load);
            let want_objects = expanded && !search_tables && meta_state.objects(s).is_none();
            if want_objects
                || (wanted
                    && schema.tables.is_none()
                    && !meta_state.is_loading(s)
                    && meta_state.error(s).is_none())
            {
                reload.push((meta.clone(), s.to_owned(), want_objects));
            }
            let children: Vec<TreeItem> = if search_tables {
                match &schema.tables {
                    Some(tables) => {
                        let nodes = self.table_nodes(conn_id, db, s, tables, m);
                        if nodes.is_empty() && only.is_none() {
                            continue;
                        }
                        nodes
                    }
                    None if load && meta_state.error(s).is_none() => {
                        vec![
                            TreeItem::new(node_id('l', &[conn_id, db, s]), "Loading…")
                                .disabled(true),
                        ]
                    }
                    None => continue,
                }
            } else if !expanded {
                placeholder(node_id('p', &[conn_id, db, s]))
            } else if let Some(e) = meta_state.error(s) {
                vec![
                    TreeItem::new(node_id('e', &[conn_id, db, s]), format!("Error: {e}"))
                        .disabled(true),
                ]
            } else {
                match &schema.tables {
                    None => {
                        vec![
                            TreeItem::new(node_id('l', &[conn_id, db, s]), "Loading…")
                                .disabled(true),
                        ]
                    }
                    Some(tables) => {
                        self.group_nodes(conn_id, driver, db, s, tables, meta_state.objects(s))
                    }
                }
            };
            if only.is_some() {
                return children;
            }
            let open = expanded || search_tables;
            items.push(
                TreeItem::new(schema_id, schema.name.clone())
                    .expanded(open)
                    .children(children),
            );
        }
        items
    }

    fn table_node(
        &self,
        conn_id: &str,
        db: &str,
        schema: &str,
        t: &TableMeta,
        tag: char,
        partitioning: Option<&Partitioning>,
    ) -> TreeItem {
        let id = node_id(tag, &[conn_id, db, schema, &t.name]);
        let open = self.expanded.contains(&id);
        let mut columns: Vec<TreeItem> = if t.columns.is_empty() && partitioning.is_none() {
            Vec::new()
        } else if !open {
            vec![TreeItem::new(node_id('q', &[conn_id, db, schema, &t.name]), "…").disabled(true)]
        } else {
            t.columns
                .iter()
                .map(|c| {
                    let tag = if c.primary_key { 'k' } else { 'c' };
                    TreeItem::new(
                        node_id(tag, &[conn_id, db, schema, &t.name, &c.name]),
                        format!("{}  {}", c.name, c.type_name),
                    )
                })
                .collect()
        };
        // Partitions of a partitioned table, each openable like a table.
        if open && let Some(p) = partitioning {
            let pid = node_id('P', &[conn_id, db, schema, &t.name]);
            let pen = self.expanded.contains(&pid);
            let children: Vec<TreeItem> = if !pen {
                vec![
                    TreeItem::new(node_id('q', &[conn_id, db, schema, &t.name, "parts"]), "…")
                        .disabled(true),
                ]
            } else {
                p.partitions
                    .iter()
                    .map(|part| self.partition_node(conn_id, db, schema, &t.name, part))
                    .collect()
            };
            // "Partitions (3)  RANGE (at)": the method is drawn muted.
            let title = format!(
                "Partitions ({})  {} ({}){}",
                p.partitions.len(),
                p.method,
                p.key.trim(),
                p.subpartition
                    .as_ref()
                    .map(|s| format!(" · sub {s}"))
                    .unwrap_or_default()
            );
            columns.push(TreeItem::new(pid, title).expanded(pen).children(children));
        }
        TreeItem::new(id, t.name.clone())
            .expanded(open)
            .children(columns)
    }

    /// A partition row ("name  bound"), with its own partitions under it
    /// when it is partitioned again (PostgreSQL).
    fn partition_node(
        &self,
        conn_id: &str,
        db: &str,
        schema: &str,
        table: &str,
        part: &rowlens_meta::Partition,
    ) -> TreeItem {
        let id = node_id('a', &[conn_id, db, schema, &part.name, table]);
        let bound = part.short_bound();
        let label = match (&part.partitioned_by, bound.is_empty()) {
            (Some(by), false) => format!("{}  {bound} · by {by}", part.name),
            (Some(by), true) => format!("{}  by {by}", part.name),
            (None, false) => format!("{}  {bound}", part.name),
            (None, true) => part.name.clone(),
        };
        let open = self.expanded.contains(&id);
        let children = part
            .children
            .iter()
            .map(|c| self.partition_node(conn_id, db, schema, table, c))
            .collect::<Vec<_>>();
        TreeItem::new(id, label).expanded(open).children(children)
    }

    fn group_nodes(
        &self,
        conn_id: &str,
        driver: DriverKind,
        db: &str,
        schema: &str,
        tables: &[TableMeta],
        objects: Option<&ObjectsState>,
    ) -> Vec<TreeItem> {
        let ready = match objects {
            Some(ObjectsState::Ready(o)) => Some(o.as_ref()),
            _ => None,
        };
        group_objects(driver, tables, ready)
            .into_iter()
            .map(|group| {
                let kind = group.kind;
                let id = node_id('g', &[conn_id, db, schema, kind.key()]);
                let open = self.expanded.contains(&id);
                let from_objects = !matches!(kind, ObjectKind::Table | ObjectKind::View);
                let pending: Option<TreeItem> = match objects {
                    _ if !from_objects => None,
                    Some(ObjectsState::Failed(e)) => Some(
                        TreeItem::new(
                            node_id('e', &[conn_id, db, schema, kind.key()]),
                            format!("Error: {e}"),
                        )
                        .disabled(true),
                    ),
                    Some(ObjectsState::Ready(_)) => None,
                    _ => Some(
                        TreeItem::new(node_id('l', &[conn_id, db, schema, kind.key()]), "Loading…")
                            .disabled(true),
                    ),
                };
                let label = if pending.is_some() {
                    kind.group_title_for(driver).to_owned()
                } else {
                    group.title_for(driver)
                };
                let children: Vec<TreeItem> = if let Some(p) = pending {
                    vec![p]
                } else if group.items.is_empty() {
                    Vec::new()
                } else if !open {
                    vec![
                        TreeItem::new(node_id('p', &[conn_id, db, schema, kind.key()]), "…")
                            .disabled(true),
                    ]
                } else {
                    group
                        .items
                        .iter()
                        .map(|item| match kind {
                            ObjectKind::Table | ObjectKind::View | ObjectKind::MaterializedView => {
                                let tag = match kind {
                                    ObjectKind::Table => 't',
                                    ObjectKind::View => 'v',
                                    _ => 'm',
                                };
                                match tables.iter().find(|t| t.name == item.name) {
                                    Some(t) => self.table_node(
                                        conn_id,
                                        db,
                                        schema,
                                        t,
                                        tag,
                                        ready.and_then(|o| o.partitions.get(&t.name)),
                                    ),
                                    None => TreeItem::new(
                                        node_id(tag, &[conn_id, db, schema, &item.name]),
                                        item.label.clone(),
                                    ),
                                }
                            }
                            ObjectKind::Routine => TreeItem::new(
                                node_id(
                                    'f',
                                    &[
                                        conn_id,
                                        db,
                                        schema,
                                        &item.name,
                                        item.extra.as_deref().unwrap_or(""),
                                    ],
                                ),
                                item.label.clone(),
                            ),
                            ObjectKind::Sequence => TreeItem::new(
                                node_id('u', &[conn_id, db, schema, &item.name]),
                                item.label.clone(),
                            ),
                            ObjectKind::Trigger => TreeItem::new(
                                node_id(
                                    'r',
                                    &[
                                        conn_id,
                                        db,
                                        schema,
                                        &item.name,
                                        item.extra.as_deref().unwrap_or(""),
                                    ],
                                ),
                                item.label.clone(),
                            ),
                        })
                        .collect()
                };
                TreeItem::new(id, label).expanded(open).children(children)
            })
            .collect()
    }

    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.retain(|id| {
            id.starts_with('F')
                || id.starts_with('C')
                || id.starts_with('d')
                || id.starts_with('s')
                || id.starts_with('g')
        });
        for slot in &self.slots {
            if slot.is_connected() {
                slot.databases.update(cx, |d, cx| d.refresh(cx));
            }
        }
    }

    fn refresh_connection(&mut self, conn_id: &str, cx: &mut Context<Self>) {
        if let Some(slot) = self.slot(conn_id)
            && slot.is_connected()
        {
            slot.databases.update(cx, |d, cx| d.refresh(cx));
        }
    }

    fn refresh_schema(&mut self, conn_id: &str, db: &str, schema: &str, cx: &mut Context<Self>) {
        let schema = schema.to_owned();
        if let Some(meta) = self.metadata(conn_id, db, cx) {
            meta.update(cx, |m, cx| {
                // A database node has no schema: read its schemas again.
                if schema.is_empty() {
                    m.refresh(cx)
                } else {
                    m.refresh_schema(&schema, cx)
                }
            });
        }
    }

    fn generate_sql(
        &mut self,
        conn_id: &str,
        db: &str,
        schema: &str,
        table: &str,
        dml: DmlKind,
        cx: &mut Context<Self>,
    ) {
        let Some(driver) = self.slot(conn_id).and_then(|s| s.databases.read(cx).kind()) else {
            return;
        };
        let Some(meta) = self.metadata(conn_id, db, cx) else {
            return;
        };
        let m = meta.read(cx);
        let introspected = match m.objects(schema) {
            Some(ObjectsState::Ready(o)) => o.tables.iter().find(|t| t.name == table).cloned(),
            _ => None,
        };
        let model = introspected.or_else(|| {
            m.catalog()
                .schema(schema)
                .and_then(|s| s.tables.as_ref())
                .and_then(|ts| ts.iter().find(|t| t.name == table))
                .map(catalog_table)
        });
        let Some(model) = model else {
            return;
        };
        let sql = dml_sql(driver, schema, &model, dml);
        cx.emit(ExplorerEvent::Object {
            conn_id: conn_id.to_owned(),
            action: ObjectAction::Sql {
                database: (!db.is_empty()).then(|| db.to_owned()),
                title: format!("{} {table}", dml.label()),
                sql,
            },
        });
    }
}

type ClickCallback = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

fn add_tool_menu_items(
    menu: PopupMenu,
    database: &Option<String>,
    schema: Option<String>,
    emit: &impl Fn(ObjectAction) -> ClickCallback,
) -> PopupMenu {
    menu.item(
        PopupMenuItem::new("ER Diagram")
            .icon(crate::icons::ER_DIAGRAM)
            .on_click(emit(ObjectAction::Diagram {
                database: database.clone(),
            })),
    )
    .item(
        PopupMenuItem::new("Query Builder")
            .icon(crate::icons::QUERY_BUILDER)
            .on_click(emit(ObjectAction::QueryBuilder {
                database: database.clone(),
            })),
    )
    .separator()
    .item(
        PopupMenuItem::new("Dump / Backup…")
            .icon(crate::icons::DUMP)
            .on_click(emit(ObjectAction::Dump {
                database: database.clone(),
                schema,
                tables: Vec::new(),
            })),
    )
    .item(
        PopupMenuItem::new("Restore…")
            .icon(crate::icons::RESTORE)
            .on_click(emit(ObjectAction::Restore {
                database: database.clone(),
            })),
    )
    .item(
        PopupMenuItem::new("Import Data…")
            .icon(crate::icons::IMPORT)
            .on_click(emit(ObjectAction::ImportData {
                database: database.clone(),
            })),
    )
}

fn connection_menu(
    explorer: WeakEntity<Explorer>,
    conn_id: String,
    mut menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let slot = explorer
        .read_with(cx, |e, _| e.slot(&conn_id).cloned())
        .ok()
        .flatten();
    let Some(slot) = slot else {
        return menu;
    };
    let connected = slot.is_connected();
    let connecting = slot.is_connecting();
    if connected {
        let exp = explorer.clone();
        let cid = conn_id.clone();
        menu = menu.item(
            PopupMenuItem::new("New Console")
                .icon(crate::icons::CONSOLE)
                .on_click(move |_, _, cx| {
                    let cid = cid.clone();
                    exp.update(cx, |_, cx| {
                        cx.emit(ExplorerEvent::NewConsole {
                            conn_id: cid,
                            database: None,
                        })
                    })
                    .ok();
                }),
        );
        let exp = explorer.clone();
        let cid = conn_id.clone();
        menu = menu.item(
            PopupMenuItem::new("Refresh")
                .icon(IconName::RefreshCw)
                .on_click(move |_, _, cx| {
                    exp.update(cx, |e, cx| e.refresh_connection(&cid, cx)).ok();
                }),
        );
        if slot.config.kind.per_database_sessions() {
            let exp = explorer.clone();
            let cid = conn_id.clone();
            let label = if slot.config.show_all_databases {
                "Show default database only"
            } else {
                "Show all databases"
            };
            menu = menu.item(PopupMenuItem::new(label).icon(icons::DATABASE).on_click(
                move |_, _, cx| {
                    let cid = cid.clone();
                    exp.update(cx, |_, cx| cx.emit(ExplorerEvent::ToggleShowAll(cid)))
                        .ok();
                },
            ));
        }
        let db_names = slot.databases.read(cx).names().to_vec();
        if slot.databases.read(cx).multi() && db_names.len() > 1 {
            let exp = explorer.clone();
            let cid = conn_id.clone();
            let visible_set = explorer
                .read_with(cx, |e, _| e.visible_dbs.get(&conn_id).cloned())
                .ok()
                .flatten();
            let shown = visible_set.as_ref().map_or(db_names.len(), |s| {
                db_names.iter().filter(|n| s.contains(*n)).count()
            });
            let title = format!("Databases ({shown}/{})", db_names.len());
            menu = menu.submenu(title, window, cx, move |sub, _, _| {
                database_filter_menu(sub, exp.clone(), &cid, &db_names, visible_set.as_ref())
            });
        }
        let exp = explorer.clone();
        let cid = conn_id.clone();
        menu = menu.separator().item(
            PopupMenuItem::new("Disconnect")
                .icon(IconName::Unplug)
                .on_click(move |_, _, cx| {
                    let cid = cid.clone();
                    exp.update(cx, |_, cx| cx.emit(ExplorerEvent::Disconnect(cid)))
                        .ok();
                }),
        );
    } else if !connecting {
        let exp = explorer.clone();
        let cid = conn_id.clone();
        menu = menu.item(PopupMenuItem::new("Connect").icon(IconName::Plug).on_click(
            move |_, _, cx| {
                let cid = cid.clone();
                exp.update(cx, |_, cx| cx.emit(ExplorerEvent::Connect(cid)))
                    .ok();
            },
        ));
    }
    if !slot.adhoc {
        let exp = explorer;
        let cid = conn_id;
        menu = menu.separator().item(
            PopupMenuItem::new("Edit Connection…")
                .icon(IconName::Pencil)
                .on_click(move |_, _, cx| {
                    let cid = cid.clone();
                    exp.update(cx, |_, cx| cx.emit(ExplorerEvent::EditConnection(cid)))
                        .ok();
                }),
        );
    }
    menu
}

/// The right-click menu of a tree node (`id` is its node id).
fn object_menu(
    explorer: WeakEntity<Explorer>,
    id: &str,
    mut menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let parts: Vec<String> = id.split(SEP).map(str::to_owned).collect();
    let Some(tag) = parts.first().map(String::as_str) else {
        return menu;
    };

    if tag == "C" {
        let conn_id = parts.get(1).cloned().unwrap_or_default();
        return connection_menu(explorer, conn_id, menu, window, cx);
    }

    let conn_id = parts.get(1).cloned().unwrap_or_default();
    let db = parts.get(2).cloned().unwrap_or_default();
    let database = (!db.is_empty()).then(|| db.clone());
    let schema = parts.get(3).cloned().unwrap_or_default();
    let name = parts.get(4).cloned().unwrap_or_default();
    let extra = parts.get(5).cloned().filter(|e| !e.is_empty());
    let kind = match tag {
        "t" => Some(ObjectKind::Table),
        "v" => Some(ObjectKind::View),
        "m" => Some(ObjectKind::MaterializedView),
        "f" => Some(ObjectKind::Routine),
        "u" => Some(ObjectKind::Sequence),
        "r" => Some(ObjectKind::Trigger),
        _ => None,
    };
    let emit = {
        let explorer = explorer.clone();
        let conn_id = conn_id.clone();
        move |action: ObjectAction| -> ClickCallback {
            let explorer = explorer.clone();
            let conn_id = conn_id.clone();
            Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let action = action.clone();
                let conn_id = conn_id.clone();
                explorer
                    .update(cx, |_, cx| {
                        cx.emit(ExplorerEvent::Object { conn_id, action })
                    })
                    .ok();
            })
        }
    };
    let copy = |text: String| {
        PopupMenuItem::new("Copy name")
            .icon(IconName::Copy)
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
            })
    };
    let refresh = {
        let explorer = explorer.clone();
        let (conn_id, db, schema) = (conn_id.clone(), db.clone(), schema.clone());
        PopupMenuItem::new("Refresh")
            .icon(IconName::RefreshCw)
            .on_click(move |_, _, cx| {
                explorer
                    .update(cx, |e, cx| e.refresh_schema(&conn_id, &db, &schema, cx))
                    .ok();
            })
    };
    let new_table = PopupMenuItem::new("New table…")
        .icon(IconName::Plus)
        .on_click(emit(ObjectAction::EditTable {
            database: database.clone(),
            schema: schema.clone(),
            table: None,
        }));

    // MongoDB and Redis have no DDL, diagrams, dumps or generated SQL: their
    // objects (collections, keys) can be opened, copied and refreshed.
    let non_sql = explorer
        .read_with(cx, |e, cx| {
            e.slot(&conn_id)
                .and_then(|s| s.databases.read(cx).kind())
                .is_some_and(|k| !k.is_sql())
        })
        .unwrap_or(false);
    if non_sql {
        return match (tag, kind) {
            ("d", _) => menu
                .item(
                    PopupMenuItem::new("New Console")
                        .icon(crate::icons::CONSOLE)
                        .on_click(emit(ObjectAction::Sql {
                            database: database.clone(),
                            title: db.clone(),
                            sql: String::new(),
                        })),
                )
                .separator()
                .item(refresh),
            (_, Some(_)) => {
                let (open_conn, open_db, open_schema, open_name) = (
                    conn_id.clone(),
                    database.clone(),
                    schema.clone(),
                    name.clone(),
                );
                let open_explorer = explorer.clone();
                menu.item(
                    PopupMenuItem::new("Open")
                        .icon(crate::icons::TABLE)
                        .on_click(move |_, _, cx| {
                            let (conn_id, database, schema, table) = (
                                open_conn.clone(),
                                open_db.clone(),
                                open_schema.clone(),
                                open_name.clone(),
                            );
                            open_explorer
                                .update(cx, |_, cx| {
                                    cx.emit(ExplorerEvent::OpenTable {
                                        conn_id,
                                        database,
                                        schema,
                                        table,
                                    })
                                })
                                .ok();
                        }),
                )
                .item(copy(name.clone()))
                .separator()
                .item(refresh)
            }
            _ => menu.item(refresh),
        };
    }

    match (tag, kind) {
        ("d", _) => {
            let target_db = (!db.is_empty()).then(|| db.clone());
            let (all_dbs, shown_dbs) = explorer
                .read_with(cx, |e, cx| {
                    let names = e
                        .slot(&conn_id)
                        .map(|s| s.databases.read(cx).names().to_vec())
                        .unwrap_or_default();
                    let shown = names
                        .iter()
                        .filter(|n| e.is_db_visible(&conn_id, n))
                        .count();
                    (names, shown)
                })
                .unwrap_or_default();
            // The last listed database cannot be hidden.
            let can_hide = shown_dbs > 1 && target_db.is_some();
            menu = menu
                .item(
                    PopupMenuItem::new("New Console")
                        .icon(crate::icons::CONSOLE)
                        .on_click(emit(ObjectAction::Sql {
                            database: target_db.clone(),
                            title: db.clone(),
                            sql: String::new(),
                        })),
                )
                .item(new_table)
                .item(
                    PopupMenuItem::new("Dashboard")
                        .icon(crate::icons::DASHBOARD)
                        .on_click(emit(ObjectAction::Dashboard {
                            database: target_db.clone(),
                        })),
                );
            menu = add_tool_menu_items(menu, &target_db, None, &emit)
                .separator()
                .item(refresh);
            if can_hide {
                let exp = explorer;
                let (cid, db_name) = (conn_id, db);
                menu = menu.item(
                    PopupMenuItem::new("Hide database from tree")
                        .icon(IconName::EyeOff)
                        .on_click(move |_, _, cx| {
                            exp.update(cx, |e, cx| {
                                e.toggle_db_visible(&cid, &db_name, &all_dbs, cx)
                            })
                            .ok();
                        }),
                );
            }
            menu
        }
        ("s", _) => add_tool_menu_items(menu.item(new_table), &database, Some(schema), &emit)
            .separator()
            .item(refresh),
        ("g", _) => {
            if name == ObjectKind::Table.key() {
                menu = menu.item(new_table).separator();
            }
            menu.item(refresh)
        }
        ("k" | "c", _) => menu.item(copy(parts.get(5).cloned().unwrap_or_default())),
        (_, Some(kind)) => {
            let target = ObjectRef {
                database: database.clone(),
                schema: schema.clone(),
                kind,
                name: name.clone(),
                extra,
            };
            let relation = matches!(
                kind,
                ObjectKind::Table | ObjectKind::View | ObjectKind::MaterializedView
            );
            if relation {
                let open = {
                    let explorer = explorer.clone();
                    let (conn_id, database, schema, table) = (
                        conn_id.clone(),
                        database.clone(),
                        schema.clone(),
                        name.clone(),
                    );
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let (conn_id, database, schema, table) = (
                            conn_id.clone(),
                            database.clone(),
                            schema.clone(),
                            table.clone(),
                        );
                        explorer
                            .update(cx, |_, cx| {
                                cx.emit(ExplorerEvent::OpenTable {
                                    conn_id,
                                    database,
                                    schema,
                                    table,
                                })
                            })
                            .ok();
                    }
                };
                menu = menu.item(
                    PopupMenuItem::new("Open")
                        .icon(crate::icons::TABLE)
                        .on_click(open),
                );
            }
            menu = menu.item(
                PopupMenuItem::new("View DDL")
                    .icon(IconName::FileText)
                    .on_click(emit(ObjectAction::ViewDdl(target.clone()))),
            );
            if relation {
                let templates: &[DmlKind] = if kind == ObjectKind::Table {
                    &DmlKind::ALL
                } else {
                    &[DmlKind::Select]
                };
                let (sub_conn, sub_db, sub_schema, sub_table) =
                    (conn_id, db, schema.clone(), name.clone());
                menu = menu.submenu("Generate SQL", window, cx, move |mut sub, _, _| {
                    for dml in templates {
                        let dml = *dml;
                        let explorer = explorer.clone();
                        let (conn_id, db, schema, table) = (
                            sub_conn.clone(),
                            sub_db.clone(),
                            sub_schema.clone(),
                            sub_table.clone(),
                        );
                        sub =
                            sub.item(PopupMenuItem::new(dml.label()).on_click(move |_, _, cx| {
                                explorer
                                    .update(cx, |e, cx| {
                                        e.generate_sql(&conn_id, &db, &schema, &table, dml, cx)
                                    })
                                    .ok();
                            }));
                    }
                    sub
                });
                menu = menu.item(
                    PopupMenuItem::new("Export all rows…")
                        .icon(crate::icons::EXPORT)
                        .on_click(emit(ObjectAction::Export(target.clone()))),
                );
                if kind == ObjectKind::Table {
                    menu = menu
                        .item(
                            PopupMenuItem::new("Import Data…")
                                .icon(crate::icons::IMPORT)
                                .on_click(emit(ObjectAction::ImportData {
                                    database: database.clone(),
                                })),
                        )
                        .item(
                            PopupMenuItem::new("Dump Table…")
                                .icon(crate::icons::DUMP)
                                .on_click(emit(ObjectAction::Dump {
                                    database: database.clone(),
                                    schema: Some(schema.clone()),
                                    tables: vec![name.clone()],
                                })),
                        );
                }
            }
            menu = menu.separator().item(copy(name.clone()));
            if kind == ObjectKind::Table {
                menu = menu.item(
                    PopupMenuItem::new("Edit table…")
                        .icon(IconName::Pencil)
                        .on_click(emit(ObjectAction::EditTable {
                            database,
                            schema,
                            table: Some(name),
                        })),
                );
            }
            if relation {
                menu = menu
                    .item(
                        PopupMenuItem::new("Drop…")
                            .icon(IconName::Trash)
                            .danger()
                            .on_click(emit(ObjectAction::Drop(target))),
                    )
                    .separator()
                    .item(refresh);
            }
            menu
        }
        _ => menu,
    }
}

impl Explorer {
    /// The explorer header: title, then New connection, Locate, the
    /// Database filter of the active connection, Collapse all and Refresh.
    fn render_toolbar(&self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let explorer = cx.entity().downgrade();
        let connected_count = self.slots.iter().filter(|s| s.is_connected()).count();
        let active = self.active_slot().filter(|s| s.is_connected()).cloned();
        let can_locate = self
            .active_conn
            .as_deref()
            .and_then(|id| self.slot(id))
            .is_some_and(|s| s.is_connected());
        // Databases the filter can hide: a multi-database server with a choice.
        let filter = active.as_ref().and_then(|slot| {
            let d = slot.databases.read(cx);
            (d.multi() && d.names().len() > 1).then(|| {
                let visible = self.visible_dbs.get(&slot.id).cloned();
                (slot.id.clone(), d.names().to_vec(), visible)
            })
        });
        let filtered = filter.as_ref().is_some_and(|(_, _, v)| v.is_some());

        h_flex()
            .h(px(30.))
            .pl_3()
            .pr_1()
            .gap_0p5()
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .child("EXPLORER"),
            )
            .when(connected_count > 0, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .id("explorer-open-count")
                        .mr_1()
                        .px_1p5()
                        .rounded_full()
                        .bg(cx.theme().success.opacity(0.14))
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(crate::contrast::text_on_tint(cx.theme().success, 0.14, cx))
                        .child(format!("{connected_count} open"))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(format!(
                                "{} open",
                                crate::results::plural(connected_count, "connection")
                            ))
                            .build(window, cx)
                        }),
                )
            })
            .child(
                Button::new("explorer-new-connection")
                    .cursor_pointer()
                    .xsmall()
                    .ghost()
                    .icon(IconName::Plus)
                    .tooltip("New connection…")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ExplorerEvent::ManageConnections))),
            )
            .child(
                Button::new("explorer-locate")
                    .cursor_pointer()
                    .xsmall()
                    .ghost()
                    .icon(IconName::Crosshair)
                    .tooltip("Reveal the active console's table")
                    .disabled(!can_locate)
                    .pointer_if(can_locate)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.locate_active(cx);
                        if this.active_table.is_none() {
                            this.scroll_to_active_db(cx);
                        }
                    })),
            )
            .when_some(filter, |this, (conn_id, names, visible)| {
                this.child(
                    Button::new("explorer-db-filter")
                        .cursor_pointer()
                        .xsmall()
                        .ghost()
                        .icon(IconName::ListFilter)
                        .selected(filtered)
                        .tooltip("Databases shown in the tree")
                        .dropdown_menu(move |menu, _, _| {
                            database_filter_menu(
                                menu,
                                explorer.clone(),
                                &conn_id,
                                &names,
                                visible.as_ref(),
                            )
                        }),
                )
            })
            .child(
                Button::new("explorer-collapse")
                    .cursor_pointer()
                    .xsmall()
                    .ghost()
                    .icon(IconName::ChevronsDownUp)
                    .tooltip("Collapse all")
                    .pointer_if(true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded.clear();
                        this.rebuild(cx);
                    })),
            )
            .child(
                Button::new("refresh-metadata")
                    .cursor_pointer()
                    .xsmall()
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .tooltip("Reload metadata for connected sources")
                    .disabled(connected_count == 0)
                    .pointer_if(connected_count > 0)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_all(cx))),
            )
    }

    /// The search box, and under it while searching: how many rows matched
    /// and what Enter does.
    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let searching = !self.search.read(cx).value().trim().is_empty();
        let status = searching.then(|| {
            let n = self.match_count;
            let text = match n {
                0 => "No matches".to_owned(),
                1 => "1 match".to_owned(),
                n => format!("{n} matches"),
            };
            let action = match &self.hit {
                Some(Hit::Table { .. }) => Some("open first"),
                Some(Hit::Database { .. }) => Some("show database"),
                Some(Hit::Connection(_)) => Some("connect"),
                None => None,
            };
            h_flex()
                .px_1()
                .pt_1()
                .gap_1()
                .text_xs()
                .text_color(muted)
                .child(div().flex_1().min_w_0().truncate().child(text))
                .when_some(action, |this, action| {
                    this.child(key_hint("↵", cx)).child(action)
                })
        });
        v_flex()
            .px_2()
            .pb_1p5()
            // Esc empties the box (and shows the whole tree again).
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && !this.search.read(cx).value().is_empty() {
                    this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.stop_propagation();
                }
            }))
            .child(
                Input::new(&self.search)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).small().text_color(muted)),
            )
            .children(status)
    }

    /// The connection file is there but cannot be read. Never shown as an
    /// empty list: the user would think the connections are gone.
    fn render_load_error(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .when(self.slots.is_empty(), |this| {
                this.flex_1().justify_center().pb_10()
            })
            .items_center()
            .gap_3()
            .px_6()
            .py_3()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .size_6()
                    .text_color(theme.danger),
            )
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .text_center()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child("Saved connections could not be read"),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        "Your file was not changed. Repair connections.toml, then retry. \
                         Until then, no connection can be saved.",
                    )),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .w_full()
                    .max_w(px(200.))
                    .child(
                        Button::new("explorer-load-retry")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .w_full()
                            .icon(IconName::RefreshCw)
                            .label("Retry")
                            .on_click(
                                cx.listener(|_, _, _, cx| {
                                    cx.emit(ExplorerEvent::ReloadConnections)
                                }),
                            ),
                    )
                    .child(
                        Button::new("explorer-load-show")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .w_full()
                            .icon(IconName::FolderOpen)
                            .label("Show file")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(ExplorerEvent::ShowConnectionsFile)
                            })),
                    ),
            )
    }

    /// No saved connection yet: say so, and offer the two ways to add one.
    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .px_6()
            .pb_10()
            .child(
                div()
                    .size_12()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(theme.primary.opacity(0.1))
                    .child(
                        Icon::new(icons::DATABASE)
                            .size_6()
                            .text_color(theme.primary),
                    ),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(div().text_sm().font_semibold().child("No connections yet"))
                    .child(
                        div()
                            .text_xs()
                            .text_center()
                            .text_color(theme.muted_foreground)
                            .child("Add a database to browse its schemas, tables and data."),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .w_full()
                    .max_w(px(200.))
                    .child(
                        Button::new("explorer-empty-new")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .w_full()
                            .icon(IconName::Plus)
                            .label("New Connection")
                            .on_click(
                                cx.listener(|_, _, _, cx| {
                                    cx.emit(ExplorerEvent::ManageConnections)
                                }),
                            ),
                    )
                    .child(
                        Button::new("explorer-empty-import")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .w_full()
                            .icon(icons::IMPORT)
                            .label("Import…")
                            .on_click(
                                cx.listener(|_, _, _, cx| {
                                    cx.emit(ExplorerEvent::ImportConnections)
                                }),
                            ),
                    ),
            )
    }
}

/// The checkbox list of the toolbar's database filter: which databases of
/// `conn_id` the tree lists (everything when `visible` is `None`).
fn database_filter_menu(
    mut menu: PopupMenu,
    explorer: WeakEntity<Explorer>,
    conn_id: &str,
    names: &[String],
    visible: Option<&HashSet<String>>,
) -> PopupMenu {
    let exp_all = explorer.clone();
    let cid_all = conn_id.to_owned();
    menu = menu
        .item(
            PopupMenuItem::new("Show all databases")
                .checked(visible.is_none())
                .on_click(move |_, _, cx| {
                    exp_all
                        .update(cx, |e, cx| e.show_all_dbs(&cid_all, cx))
                        .ok();
                }),
        )
        .separator();
    let shown_count = visible.map_or(names.len(), |s| {
        names.iter().filter(|n| s.contains(*n)).count()
    });
    for name in names {
        let shown = visible.is_none_or(|s| s.contains(name));
        // At least one database stays listed: the last one cannot be unticked.
        let last = shown && shown_count <= 1;
        let (exp, cid, db, all) = (
            explorer.clone(),
            conn_id.to_owned(),
            name.clone(),
            names.to_vec(),
        );
        menu = menu.item(
            PopupMenuItem::new(name.clone())
                .checked(shown)
                .disabled(last)
                .on_click(move |_, _, cx| {
                    exp.update(cx, |e, cx| e.toggle_db_visible(&cid, &db, &all, cx))
                        .ok();
                }),
        );
    }
    menu
}

/// Left padding of a top-level row; each level indents one chevron further.
const ROW_PAD: f32 = 6.;
/// Width of the chevron slot, and so of one indent level.
const INDENT: f32 = 14.;

fn row_indent(depth: usize) -> Pixels {
    px(ROW_PAD + INDENT * depth as f32)
}

/// One thin line per ancestor level, under that ancestor's chevron, so deep
/// rows show what they belong to.
fn indent_guides(depth: usize, cx: &App) -> impl Iterator<Item = Div> + use<> {
    let color = cx.theme().border.opacity(0.7);
    (0..depth).map(move |level| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(ROW_PAD + INDENT * level as f32 + INDENT / 2.))
            .w(px(1.))
            .bg(color)
    })
}

/// The disclosure arrow of a folder row (an empty slot on a leaf, so every
/// icon of one level lines up).
fn chevron_slot(folder: bool, open: bool, cx: &App) -> Div {
    div()
        .w(px(INDENT))
        .flex_shrink_0()
        .flex()
        .justify_center()
        .when(folder, |this| {
            this.child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .xsmall()
                .text_color(cx.theme().muted_foreground),
            )
        })
}

/// A small keyboard key ("↵").
fn key_hint(key: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex_shrink_0()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        .text_size(px(10.))
        .line_height(px(13.))
        .text_color(theme.muted_foreground)
        .child(key)
}

/// A muted count at the end of a row ("12").
fn count_pill(text: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex_shrink_0()
        .px_1p5()
        .rounded_full()
        .bg(theme.secondary)
        .text_size(px(10.))
        .line_height(px(15.))
        .text_color(theme.muted_foreground)
        .child(text.into())
}

/// A tinted bar at the left edge of the active row.
fn active_bar(color: Hsla) -> Div {
    div()
        .absolute()
        .left_0()
        .top(px(4.))
        .bottom(px(4.))
        .w(px(2.))
        .rounded_full()
        .bg(color)
}

/// A row's name with the buttons shown while the row is hovered. They sit over
/// the right end of the name, on the row's own hover colour, so they never
/// cover the badges after it nor move them.
fn name_with_actions(name: AnyElement, selected: bool, buttons: Vec<Button>, cx: &App) -> Div {
    let theme = cx.theme();
    let tint = match (selected, theme.list.active_highlight) {
        (true, true) => theme.list_active,
        (true, false) => theme.accent,
        (false, _) => theme.list_hover,
    };
    // A narrow row keeps this much, so the buttons do not reach the icon.
    let room = px(ACTION_WIDTH * buttons.len() as f32);
    h_flex()
        .relative()
        .flex_1()
        .min_w(room)
        .child(name)
        .when(!buttons.is_empty(), |this| {
            this.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .invisible()
                    .group_hover("explorer-row", |s| s.visible())
                    .bg(theme.sidebar)
                    .child(
                        h_flex()
                            .h_full()
                            .pl_1()
                            .gap_0p5()
                            .bg(tint)
                            .children(buttons),
                    ),
            )
        })
}

/// Room one hover button takes, its gap included.
const ACTION_WIDTH: f32 = 24.;

fn row_button(id: impl Into<ElementId>, icon: IconName, tooltip: &'static str) -> Button {
    Button::new(id)
        .cursor_pointer()
        .xsmall()
        .ghost()
        .icon(icon)
        .tooltip(tooltip)
}

/// A row's name, with the part the search matched highlighted.
fn name_text(text: SharedString, highlight: Option<Range<usize>>, cx: &App) -> AnyElement {
    match highlight {
        Some(range) => {
            let color = cx.theme().primary;
            StyledText::new(text)
                .with_highlights([(
                    range,
                    HighlightStyle {
                        color: Some(color),
                        font_weight: Some(FontWeight::BOLD),
                        background_color: Some(color.opacity(0.16)),
                        ..Default::default()
                    },
                )])
                .into_any_element()
        }
        None => text.into_any_element(),
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let explorer = cx.entity().downgrade();
        let tree_menu_explorer = explorer.clone();
        let matcher = Matcher::new(&self.search.read(cx).value());
        let searching = !matcher.is_empty();
        let hit_id = self.hit_id.clone();

        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .min_w_0()
            .child(self.render_toolbar(window, cx))
            // Always there once a connection exists: no extra click to search.
            .when(!self.slots.is_empty(), |this| {
                this.child(self.render_search(cx))
            })
            .map(|this| match self.load_error.is_some() {
                // Above the connections opened without saving, if any.
                true => this.child(self.render_load_error(cx)),
                false if self.slots.is_empty() => this.child(self.render_empty(cx)),
                false => this,
            })
            .child(
                div().flex_1().min_h_0().child(
                    tree(&self.tree, move |ix, entry, selected, _, cx| {
                        let item = entry.item();
                        let id = item.id.to_string();
                        let parts: Vec<&str> = id.split(SEP).collect();
                        let tag = parts.first().copied().unwrap_or_default();
                        let depth = entry.depth();
                        let is_hit = hit_id.as_ref().is_some_and(|h| *h == item.id);

                        // Connection row: driver icon with its state, badges and hover actions.
                        if tag == "C" {
                            let conn_id = parts.get(1).copied().unwrap_or_default().to_string();
                            let slot = explorer
                                .read_with(cx, |e, _| e.slot(&conn_id).cloned())
                                .ok()
                                .flatten();
                            if let Some(slot) = slot {
                                let active_conn = explorer
                                    .read_with(cx, |e, _| {
                                        e.active_conn.as_deref() == Some(&conn_id)
                                    })
                                    .unwrap_or(false);
                                let highlight = searching
                                    .then(|| matcher.highlight("C", &slot.config.display_name()))
                                    .flatten();
                                return render_connection_row(
                                    ix,
                                    &slot,
                                    ConnRowState {
                                        selected,
                                        is_active: active_conn,
                                        depth,
                                        expanded: entry.is_expanded(),
                                        highlight,
                                        is_hit,
                                    },
                                    explorer.clone(),
                                    cx,
                                );
                            }
                        }

                        let folder = if entry.is_expanded() {
                            icons::FOLDER_OPEN
                        } else {
                            icons::FOLDER
                        };
                        let (icon, tint) = match tag {
                            "F" | "P" | "g" => (Some(folder), None),
                            "d" | "x" => (Some(icons::DATABASE), Some(icons::Tint::Database)),
                            "s" | "X" => (Some(icons::SCHEMA), None),
                            "t" | "a" => (Some(icons::TABLE), Some(icons::Tint::Table)),
                            "v" => (Some(icons::VIEW), Some(icons::Tint::View)),
                            "m" => (Some(icons::MATERIALIZED_VIEW), Some(icons::Tint::View)),
                            "f" => (Some(icons::ROUTINE), Some(icons::Tint::Routine)),
                            "u" => (Some(icons::SEQUENCE), Some(icons::Tint::Sequence)),
                            "r" => (Some(icons::TRIGGER), Some(icons::Tint::Trigger)),
                            "k" => (Some(icons::KEY_COLUMN), Some(icons::Tint::Key)),
                            "c" => (Some(icons::COLUMN), None),
                            "H" => (Some(IconName::EyeOff), None),
                            "n" => (Some(IconName::Search), None),
                            "e" => (Some(IconName::CircleAlert), None),
                            _ => (None, None),
                        };
                        let target = match parts.as_slice() {
                            ["t" | "v" | "m", conn_id, db, schema, table] => Some((
                                (*conn_id).to_string(),
                                (!db.is_empty()).then(|| (*db).to_string()),
                                (*schema).to_string(),
                                (*table).to_string(),
                            )),
                            _ => None,
                        };
                        let partition = match parts.as_slice() {
                            ["a", conn_id, db, schema, part, table] => Some((
                                (*conn_id).to_string(),
                                (!db.is_empty()).then(|| (*db).to_string()),
                                (*schema).to_string(),
                                (*table).to_string(),
                                (*part).to_string(),
                            )),
                            _ => None,
                        };
                        let jump = match parts.as_slice() {
                            ["x" | "X", conn_id, name] => {
                                Some(((*conn_id).to_string(), (*name).to_string()))
                            }
                            _ => None,
                        };
                        // A database that already lists its matches: a click
                        // while searching makes it the active one too.
                        let db_select = match parts.as_slice() {
                            ["d", conn_id, name] | ["s", conn_id, "", name] if searching => {
                                Some(((*conn_id).to_string(), (*name).to_string()))
                            }
                            _ => None,
                        };
                        let is_active = explorer
                            .read_with(cx, |e, _| e.is_active_node(tag, &parts))
                            .unwrap_or(false);
                        let header = tag == "h";
                        // "N hidden — Show all" under a connection with a database filter.
                        let show_hidden = match parts.as_slice() {
                            ["H", conn_id] => Some((*conn_id).to_string()),
                            _ => None,
                        };

                        // Table-like rows: an arrow (only) unfolds them. A
                        // partition partitioned again unfolds the same way.
                        let relation = matches!(tag, "t" | "v" | "m" | "a");
                        let folder_row = entry.is_folder() && !entry.is_disabled();
                        let unfold =
                            (relation && folder_row).then(|| (id.clone(), entry.is_expanded()));

                        // "name  detail" (a column's type, a trigger's table,
                        // a routine's signature, "(default)"): the detail is
                        // muted. A group's "Tables (12)" shows its count as a pill.
                        let label = item.label.clone();
                        let mut count: Option<String> = None;
                        let (name, detail): (SharedString, Option<SharedString>) = match tag {
                            "c" | "k" | "a" | "r" | "P" | "d" | "x" => label
                                .split_once("  ")
                                .map(|(n, d)| (n.to_owned().into(), Some(d.to_owned().into()))),
                            // A routine's signature after its name.
                            "f" => label.find('(').filter(|&i| i > 0).map(|i| {
                                (
                                    label[..i].to_owned().into(),
                                    Some(label[i..].to_owned().into()),
                                )
                            }),
                            "g" => label
                                .strip_suffix(')')
                                .and_then(|l| l.rsplit_once(" ("))
                                .map(|(n, c)| {
                                    count = Some(c.to_owned());
                                    (n.to_owned().into(), None)
                                }),
                            _ => None,
                        }
                        .unwrap_or((label.clone(), None));
                        let highlight = searching.then(|| matcher.highlight(tag, &name)).flatten();

                        // Quick actions on hover, so the common step on each
                        // kind of row needs no context menu.
                        let mut actions: Vec<Button> = Vec::new();
                        match parts.as_slice() {
                            ["t" | "v" | "m", ..] => {
                                if let Some((conn_id, database, schema, table)) = target.clone() {
                                    let exp = explorer.clone();
                                    actions.push(
                                        row_button(
                                            ("row-open", ix),
                                            IconName::ArrowUpRight,
                                            "Open data",
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                cx.stop_propagation();
                                                let (conn_id, database, schema, table) = (
                                                    conn_id.clone(),
                                                    database.clone(),
                                                    schema.clone(),
                                                    table.clone(),
                                                );
                                                exp.update(cx, |_, cx| {
                                                    cx.emit(ExplorerEvent::OpenTable {
                                                        conn_id,
                                                        database,
                                                        schema,
                                                        table,
                                                    })
                                                })
                                                .ok();
                                            },
                                        ),
                                    );
                                }
                            }
                            ["d", conn_id, db] => {
                                let (exp, conn_id, db) =
                                    (explorer.clone(), (*conn_id).to_owned(), (*db).to_owned());
                                actions.push(
                                    row_button(
                                        ("row-console", ix),
                                        icons::CONSOLE,
                                        "New console here",
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            cx.stop_propagation();
                                            let (conn_id, database) =
                                                (conn_id.clone(), Some(db.clone()));
                                            exp.update(cx, |_, cx| {
                                                cx.emit(ExplorerEvent::NewConsole {
                                                    conn_id,
                                                    database,
                                                })
                                            })
                                            .ok();
                                        },
                                    ),
                                );
                            }
                            ["s", conn_id, db, schema] => {
                                let (exp, conn_id, db, schema) = (
                                    explorer.clone(),
                                    (*conn_id).to_owned(),
                                    (*db).to_owned(),
                                    (*schema).to_owned(),
                                );
                                actions.push(
                                    row_button(("row-refresh", ix), IconName::RefreshCw, "Refresh")
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            exp.update(cx, |e, cx| {
                                                e.refresh_schema(&conn_id, &db, &schema, cx)
                                            })
                                            .ok();
                                        }),
                                );
                            }
                            ["g", conn_id, db, schema, key] if *key == ObjectKind::Table.key() => {
                                let sql = explorer
                                    .read_with(cx, |e, cx| {
                                        e.slot(conn_id)
                                            .and_then(|s| s.databases.read(cx).kind())
                                            .is_some_and(|k| k.is_sql())
                                    })
                                    .unwrap_or(false);
                                if sql {
                                    let (exp, conn_id) = (explorer.clone(), (*conn_id).to_owned());
                                    let action = ObjectAction::EditTable {
                                        database: (!db.is_empty()).then(|| (*db).to_owned()),
                                        schema: (*schema).to_owned(),
                                        table: None,
                                    };
                                    actions.push(
                                        row_button(
                                            ("row-new-table", ix),
                                            IconName::Plus,
                                            "New table…",
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                cx.stop_propagation();
                                                let (conn_id, action) =
                                                    (conn_id.clone(), action.clone());
                                                exp.update(cx, |_, cx| {
                                                    cx.emit(ExplorerEvent::Object {
                                                        conn_id,
                                                        action,
                                                    })
                                                })
                                                .ok();
                                            },
                                        ),
                                    );
                                }
                            }
                            _ => {}
                        }

                        // Rows that just appeared (an expanded node's children,
                        // freshly loaded objects) fade in.
                        let reveal_key = explorer
                            .read_with(cx, |e, _| e.reveal_key(&id))
                            .unwrap_or_default();
                        let muted = cx.theme().muted_foreground;
                        let primary = cx.theme().primary;
                        let item_selected = selected && !is_active;
                        let unfold_explorer = explorer.clone();
                        let chevron = chevron_slot(folder_row, entry.is_expanded(), cx);
                        let chevron = match unfold {
                            Some((id, open)) => chevron
                                .id(("unfold", ix))
                                .cursor_pointer()
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    unfold_explorer
                                        .update(cx, |e, cx| e.set_expanded(&id, !open, cx))
                                        .ok();
                                })
                                .into_any_element(),
                            None => chevron.into_any_element(),
                        };

                        let (
                            open_explorer,
                            part_explorer,
                            hidden_explorer,
                            db_explorer,
                            jump_explorer,
                        ) = (
                            explorer.clone(),
                            explorer.clone(),
                            explorer.clone(),
                            explorer.clone(),
                            explorer.clone(),
                        );
                        ListItem::new(("explorer-row", ix))
                            .group("explorer-row")
                            .selected(item_selected)
                            .mx_1()
                            .rounded_md()
                            .when(is_active, |this| this.bg(primary.opacity(0.14)))
                            .pl(row_indent(depth))
                            .pr_2()
                            .children(indent_guides(depth, cx))
                            .when(is_active, |this| this.child(active_bar(primary)))
                            .child(crate::motion::reveal(
                                reveal_key,
                                h_flex()
                                    .gap_1p5()
                                    .min_w_0()
                                    .text_sm()
                                    .when(entry.is_disabled(), |this| this.text_color(muted))
                                    .when(tag == "e", |this| this.text_color(cx.theme().danger))
                                    .when(is_active, |this| {
                                        this.font_semibold().text_color(cx.theme().foreground)
                                    })
                                    .when(header, |this| this.mt_2().text_xs().font_semibold())
                                    .when(show_hidden.is_some(), |this| {
                                        this.text_xs().text_color(primary)
                                    })
                                    .child(chevron)
                                    .when(tag == "l", |this| {
                                        this.child(Spinner::new().xsmall().color(muted))
                                    })
                                    .when_some(icon, |this, icon| {
                                        this.child(
                                            Icon::new(icon).small().flex_shrink_0().text_color(
                                                match (is_active, tint, tag) {
                                                    (true, _, _) => primary,
                                                    (false, _, "e") => cx.theme().danger,
                                                    (false, _, "H") => primary,
                                                    (false, Some(t), _) => t.color(cx),
                                                    (false, None, _) => muted,
                                                },
                                            ),
                                        )
                                    })
                                    .child(name_with_actions(
                                        match detail {
                                            Some(detail) => h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .child(name_text(name, highlight, cx)),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(muted)
                                                        .child(detail),
                                                )
                                                .into_any_element(),
                                            None => div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .child(name_text(name, highlight, cx))
                                                .into_any_element(),
                                        },
                                        item_selected,
                                        actions,
                                        cx,
                                    ))
                                    .when(tag == "l", |this| {
                                        this.child(
                                            Skeleton::new().w(px(64.)).h(px(10.)).rounded_sm(),
                                        )
                                    })
                                    .when_some(count, |this, count| {
                                        this.child(
                                            count_pill(count, cx)
                                                .id(("row-count", ix))
                                                .test_support(),
                                        )
                                    })
                                    .when(jump.is_some() && !is_hit, |this| {
                                        this.child(div().text_xs().text_color(muted).child("Show"))
                                    })
                                    .when(is_hit, |this| this.child(key_hint("↵", cx))),
                            ))
                            .when_some(target, |this, (conn_id, database, schema, table)| {
                                this.cursor_pointer().on_click(move |event, window, cx| {
                                    if event.click_count() == 1 {
                                        open_explorer
                                            .update(cx, |_, cx| {
                                                cx.emit(ExplorerEvent::ShowTable {
                                                    conn_id: conn_id.clone(),
                                                    database: database.clone(),
                                                    schema: schema.clone(),
                                                    table: table.clone(),
                                                })
                                            })
                                            .ok();
                                    } else if event.click_count() == 2 {
                                        open_explorer
                                            .update(cx, |e, cx| {
                                                e.open_table(
                                                    conn_id.clone(),
                                                    database.clone(),
                                                    schema.clone(),
                                                    table.clone(),
                                                    window,
                                                    cx,
                                                )
                                            })
                                            .ok();
                                    }
                                })
                            })
                            .when_some(
                                partition,
                                |this, (conn_id, database, schema, table, part)| {
                                    this.cursor_pointer().on_click(move |event, _, cx| {
                                        if event.click_count() == 2 {
                                            part_explorer
                                                .update(cx, |_, cx| {
                                                    cx.emit(ExplorerEvent::OpenPartition {
                                                        conn_id: conn_id.clone(),
                                                        database: database.clone(),
                                                        schema: schema.clone(),
                                                        table: table.clone(),
                                                        partition: part.clone(),
                                                    })
                                                })
                                                .ok();
                                        }
                                    })
                                },
                            )
                            .when_some(show_hidden, |this, conn_id| {
                                this.cursor_pointer().on_click(move |_, _, cx| {
                                    let cid = conn_id.clone();
                                    hidden_explorer
                                        .update(cx, |e, cx| e.show_all_dbs(&cid, cx))
                                        .ok();
                                })
                            })
                            .when_some(db_select, |this, (conn_id, name)| {
                                this.cursor_pointer().on_click(move |event, _, cx| {
                                    if event.click_count() == 1 {
                                        db_explorer
                                            .update(cx, |e, cx| {
                                                e.reveal_database(conn_id.clone(), name.clone(), cx)
                                            })
                                            .ok();
                                    }
                                })
                            })
                            .when_some(jump, |this, (conn_id, name)| {
                                this.cursor_pointer().on_click(move |_, _, cx| {
                                    jump_explorer
                                        .update(cx, |e, cx| {
                                            e.reveal_database(conn_id.clone(), name.clone(), cx)
                                        })
                                        .ok();
                                })
                            })
                    })
                    .context_menu(move |_, entry, menu, window, cx| {
                        object_menu(
                            tree_menu_explorer.clone(),
                            &entry.item().id,
                            menu,
                            window,
                            cx,
                        )
                    })
                    .h_full(),
                ),
            )
    }
}

/// How a connection row is drawn, beside its slot.
struct ConnRowState {
    selected: bool,
    is_active: bool,
    depth: usize,
    expanded: bool,
    /// The part of the name the search matched.
    highlight: Option<Range<usize>>,
    /// Enter in the search box connects to it.
    is_hit: bool,
}

/// A connection row: driver icon with a state dot, name, badges and hover actions.
fn render_connection_row(
    ix: usize,
    slot: &ExplorerSlot,
    row: ConnRowState,
    explorer: WeakEntity<Explorer>,
    cx: &App,
) -> ListItem {
    let theme = cx.theme();
    let conn_id = slot.id.clone();
    let connected = slot.is_connected();
    let connecting = slot.is_connecting();
    let failed = matches!(slot.state, ExplorerSlotState::Failed(_));
    let error: Option<SharedString> = match &slot.state {
        ExplorerSlotState::Failed(error) => Some(error.clone().into()),
        _ => None,
    };
    let env_color = environment_color(slot.config.environment, cx);
    let accent = env_color.unwrap_or(theme.primary);
    let item_selected = row.selected && !row.is_active;
    let dot_gen = explorer
        .read_with(cx, |e, _| e.dot_gen(&slot.id))
        .unwrap_or(0);
    let db_names = if connected {
        slot.databases.read(cx).names()
    } else {
        &[]
    };
    let db_count = db_names.len();
    let shown_count = if connected && db_count > 1 {
        explorer
            .read_with(cx, |e, _| {
                e.visible_dbs
                    .get(&conn_id)
                    .map(|s| db_names.iter().filter(|n| s.contains(*n)).count())
            })
            .ok()
            .flatten()
    } else {
        None
    };
    // How many databases it lists ("3/12" with a filter).
    let db_badge: Option<String> = match (&slot.state, shown_count) {
        (ExplorerSlotState::Connected { .. }, Some(shown)) if shown < db_count => {
            Some(format!("{shown}/{db_count}"))
        }
        (ExplorerSlotState::Connected { .. }, _) if db_count > 1 => Some(format!("{db_count}")),
        _ => None,
    };

    // The driver icon carries the state: a green dot when connected, a red
    // one when the last attempt failed, faded while disconnected.
    let state_dot = {
        let dot = div()
            .absolute()
            .right(px(-2.))
            .bottom(px(-2.))
            .size(px(7.))
            .rounded_full()
            .border_1()
            .border_color(theme.sidebar);
        if connected {
            // The fill fades in when the state flips (the key carries it).
            Some(
                crate::motion::dot_change(
                    SharedString::from(format!("dot-ok-{}-{dot_gen}", slot.id)),
                    dot.bg(theme.success),
                )
                .into_any_element(),
            )
        } else if failed && !connecting {
            Some(
                crate::motion::dot_change(
                    SharedString::from(format!("dot-fail-{}-{dot_gen}", slot.id)),
                    dot.bg(theme.danger),
                )
                .into_any_element(),
            )
        } else {
            None
        }
    };
    let driver_icon = div()
        .relative()
        .size_4()
        .flex_shrink_0()
        .when(!connected && !connecting, |this| this.opacity(0.6))
        .child(crate::assets::config_icon(&slot.config).size_4())
        .children(state_dot);

    let mut actions: Vec<Button> = Vec::new();
    if connected {
        let (exp, cid) = (explorer.clone(), conn_id.clone());
        actions.push(
            row_button(("conn-console", ix), icons::CONSOLE, "New console").on_click(
                move |_, _, cx| {
                    cx.stop_propagation();
                    let conn_id = cid.clone();
                    exp.update(cx, |_, cx| {
                        cx.emit(ExplorerEvent::NewConsole {
                            conn_id,
                            database: None,
                        })
                    })
                    .ok();
                },
            ),
        );
        let (exp, cid) = (explorer.clone(), conn_id.clone());
        actions.push(
            row_button(("conn-disconnect", ix), IconName::Unplug, "Disconnect").on_click(
                move |_, _, cx| {
                    cx.stop_propagation();
                    let cid = cid.clone();
                    exp.update(cx, |_, cx| cx.emit(ExplorerEvent::Disconnect(cid)))
                        .ok();
                },
            ),
        );
    } else if !connecting {
        let (exp, cid) = (explorer.clone(), conn_id.clone());
        actions.push(
            row_button(("conn-connect", ix), IconName::Plug, "Connect").on_click(
                move |_, _, cx| {
                    cx.stop_propagation();
                    let cid = cid.clone();
                    exp.update(cx, |_, cx| cx.emit(ExplorerEvent::Connect(cid)))
                        .ok();
                },
            ),
        );
    }

    let cid_click = conn_id;
    let exp_click = explorer;

    ListItem::new(("explorer-row", ix))
        .group("explorer-row")
        .selected(item_selected)
        .mx_1()
        .rounded_md()
        .when(row.is_active, |this| this.bg(accent.opacity(0.16)))
        .pl(row_indent(row.depth))
        .pr_2()
        .cursor_pointer()
        .children(indent_guides(row.depth, cx))
        .when(row.is_active, |this| this.child(active_bar(accent)))
        .child(
            h_flex()
                .gap_1p5()
                .min_w_0()
                .text_sm()
                .when(!connected && !connecting, |this| {
                    this.text_color(theme.muted_foreground)
                })
                .when(row.is_active, |this| {
                    this.font_semibold().text_color(theme.foreground)
                })
                .when(connected && !row.is_active, |this| this.font_medium())
                .child(chevron_slot(connected, row.expanded, cx))
                .child(driver_icon)
                .child(name_with_actions(
                    {
                        // Hover shows where it points (the full file path for SQLite).
                        let mut target = slot.config.display_target();
                        if let ExplorerSlotState::Failed(err) = &slot.state {
                            if !target.is_empty() {
                                target.push('\n');
                            }
                            target.push_str(err);
                        }
                        if !connected && !connecting {
                            if !target.is_empty() {
                                target.push('\n');
                            }
                            target.push_str("Double-click to connect");
                        }
                        let target: SharedString = target.into();
                        div()
                            .id(SharedString::from(format!("conn-name-{}", slot.config.id)))
                            .min_w_0()
                            .truncate()
                            .when(!target.is_empty(), |this| {
                                this.tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(target.clone())
                                        .build(window, cx)
                                })
                            })
                            .child(name_text(
                                slot.config.display_name().into(),
                                row.highlight.clone(),
                                cx,
                            ))
                            .into_any_element()
                    },
                    item_selected,
                    actions,
                    cx,
                ))
                .when(slot.config.read_only, |this| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .px_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(theme.border)
                            .text_size(px(9.))
                            .line_height(px(12.))
                            .text_color(theme.muted_foreground)
                            .child("RO"),
                    )
                })
                .when(connecting, |this| {
                    this.child(Spinner::new().xsmall().color(theme.primary))
                })
                .when(failed && !connecting, |this| {
                    this.child(
                        div()
                            .id(("conn-failed", ix))
                            .when_some(error.clone(), |this, error| {
                                this.tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(error.clone())
                                        .build(window, cx)
                                })
                            })
                            .test_support()
                            .flex_shrink_0()
                            .child(
                                Icon::new(IconName::CircleAlert)
                                    .xsmall()
                                    .text_color(theme.danger),
                            ),
                    )
                })
                .when_some(db_badge, |this, badge| {
                    this.child(count_pill(badge, cx).id(("row-count", ix)).test_support())
                })
                .when(row.is_hit, |this| this.child(key_hint("↵", cx)))
                // Last, so badges line up at the right edge on every row.
                .children(environment_tag(slot.config.environment, cx)),
        )
        .on_click(move |event, _, cx| {
            let cid = cid_click.clone();
            if event.click_count() == 2 && !connected && !connecting {
                exp_click
                    .update(cx, |_, cx| cx.emit(ExplorerEvent::Connect(cid)))
                    .ok();
            } else if connected {
                exp_click
                    .update(cx, |e, cx| {
                        e.active_conn = Some(cid.clone());
                        e.active_db = None;
                        e.active_table = None;
                        cx.emit(ExplorerEvent::SelectConnection(cid));
                        e.rebuild(cx);
                    })
                    .ok();
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{Matcher, count_hits, first_hit, is_relation_id, match_range, node_id};
    use gpui_kit::component::tree::TreeItem;

    #[test]
    fn match_range_ignores_case() {
        assert_eq!(match_range("UserAccounts", "acc"), Some(4..7));
        assert_eq!(match_range("users", "users"), Some(0..5));
        assert_eq!(match_range("users", ""), None);
        assert_eq!(match_range("users", "orders"), None);
        assert_eq!(match_range("us", "users"), None);
        // Non-ASCII names keep their byte offsets.
        assert_eq!(match_range("Đơn_hàng", "hàng"), Some(6..11));
    }

    #[test]
    fn highlight_follows_the_dotted_query() {
        let m = Matcher::new("pub.us");
        assert_eq!(m.highlight("t", "users"), Some(0..2));
        assert_eq!(m.highlight("s", "public"), Some(0..3));
        assert_eq!(m.highlight("d", "public"), None);
        let m = Matcher::new("Ord");
        assert_eq!(m.highlight("t", "orders"), Some(0..3));
        assert_eq!(m.highlight("d", "shop_orders"), Some(5..8));
        // Columns are never matched, so never highlighted.
        assert_eq!(m.highlight("c", "order_id"), None);
    }

    #[test]
    fn search_counts_and_targets_the_first_match() {
        let items = vec![
            TreeItem::new(node_id('C', &["off"]), "off"),
            TreeItem::new(node_id('C', &["pg"]), "pg").children(vec![
                TreeItem::new(node_id('s', &["pg", "", "public"]), "public").children(vec![
                    TreeItem::new(node_id('t', &["pg", "", "public", "users"]), "users"),
                    TreeItem::new(node_id('v', &["pg", "", "public", "v_users"]), "v_users"),
                ]),
            ]),
        ];
        // The disconnected connection, then the table and the view.
        assert_eq!(count_hits(&items), 3);
        let (_, id) = first_hit(&items[1..]).expect("a table matches");
        assert_eq!(id.as_ref(), node_id('t', &["pg", "", "public", "users"]));
    }

    #[test]
    fn only_table_like_nodes_are_relations() {
        // Tables, views and partitions (which may hold partitions).
        for tag in ['t', 'v', 'm', 'a'] {
            assert!(is_relation_id(&node_id(tag, &["c", "", "public", "users"])));
        }
        // The partitions folder, columns and groups are not.
        for tag in ['P', 'c', 'k', 'g', 's', 'd', 'C'] {
            assert!(!is_relation_id(&node_id(
                tag,
                &["c", "", "public", "users"]
            )));
        }
        assert!(!is_relation_id("tables"));
    }
}

/// The explorer in a real (headless) window: rows are drawn, hovered and
/// clicked through GPUI's own hit testing, so a button that only shows on
/// hover is pressed the way a user presses it.
#[cfg(test)]
mod ui_tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, ElementId, Entity, SharedString, TestAppContext, WindowHandle, px, size,
    };
    use rowlens_core::ConnectionConfig;

    use futures::StreamExt as _;

    use super::{Explorer, ExplorerEvent, node_id};
    use crate::connections::Source;
    use crate::databases::Databases;
    use crate::objects::{ObjectAction, ObjectKind};
    use crate::slots::{ExplorerSlot, ExplorerSlotState};

    type Log = Rc<RefCell<Vec<String>>>;

    fn describe(event: &ExplorerEvent) -> String {
        match event {
            ExplorerEvent::OpenTable { table, .. } => format!("open {table}"),
            ExplorerEvent::ShowTable { table, .. } => format!("show {table}"),
            ExplorerEvent::OpenPartition { partition, .. } => format!("partition {partition}"),
            ExplorerEvent::Object { action, .. } => match action {
                ObjectAction::EditTable {
                    schema,
                    table: None,
                    ..
                } => format!("new table in {schema}"),
                _ => "object".into(),
            },
            ExplorerEvent::Connect(id) => format!("connect {id}"),
            ExplorerEvent::SelectConnection(id) => format!("select {id}"),
            ExplorerEvent::Disconnect(id) => format!("disconnect {id}"),
            ExplorerEvent::EditConnection(id) => format!("edit {id}"),
            ExplorerEvent::ToggleShowAll(id) => format!("show all {id}"),
            ExplorerEvent::NewConsole { conn_id, database } => {
                format!("console {conn_id} {}", database.as_deref().unwrap_or("-"))
            }
            ExplorerEvent::ManageConnections => "manage".into(),
            ExplorerEvent::ImportConnections => "import".into(),
            ExplorerEvent::ReloadConnections => "reload".into(),
            ExplorerEvent::ShowConnectionsFile => "show file".into(),
        }
    }

    fn open(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<Explorer>, Log) {
        crate::test_support::isolate_config_dir();
        // Drivers run on the app's Tokio runtime.
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (handle, explorer) = cx.update(|cx| {
            let options = gpui_kit::WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: Default::default(),
                    size: size(px(320.), px(700.)),
                })),
                ..Default::default()
            };
            let (window, view) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Explorer::new(window, cx))
            })
            .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        });
        let log: Log = Rc::default();
        let sink = log.clone();
        cx.update(|cx| {
            cx.subscribe(&explorer, move |_, event, _| {
                sink.borrow_mut().push(describe(event))
            })
            .detach()
        });
        (handle, explorer, log)
    }

    fn frame(cx: &mut TestAppContext, handle: WindowHandle<Root>) {
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }

    /// Render until `done` holds (driver work finishes on other threads).
    fn wait_for(
        cx: &mut TestAppContext,
        handle: WindowHandle<Root>,
        what: &str,
        done: impl Fn(&mut TestAppContext) -> bool,
    ) {
        let start = Instant::now();
        loop {
            frame(cx, handle);
            if done(cx) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "timed out: {what}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn click(cx: &mut TestAppContext, handle: WindowHandle<Root>, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
        frame(cx, handle);
    }

    /// Hover row `ix` (its buttons show only then), then click `id` on it.
    fn click_on_row(
        cx: &mut TestAppContext,
        handle: WindowHandle<Root>,
        ix: usize,
        id: impl Into<ElementId>,
    ) {
        let id = id.into();
        cx.update_window(handle.into(), |_, window, cx| {
            // Point at the header first: no row is hovered.
            window.hover("explorer-collapse", cx);
            window.render_frame(cx);
            assert!(
                !window.find(id.clone()).visible(),
                "{id:?} shows before its row is hovered"
            );
            window.hover(("explorer-row", ix), cx);
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
        frame(cx, handle);
    }

    /// While row `ix` is hovered, its last button ends before `badge` starts.
    fn button_leaves_badge(
        cx: &mut TestAppContext,
        handle: WindowHandle<Root>,
        ix: usize,
        button: &'static str,
        badge: &'static str,
    ) {
        cx.update_window(handle.into(), |_, window, cx| {
            window.hover(("explorer-row", ix), cx);
            window.render_frame(cx);
            let button_bounds = window.find((button, ix)).bounds();
            let badge_bounds = window.find((badge, ix)).bounds();
            assert!(
                button_bounds.right() <= badge_bounds.left(),
                "{button} {button_bounds:?} covers {badge} {badge_bounds:?}"
            );
            // A long name is cut; it does not push the badge out.
            let row = window.find(("explorer-row", ix)).bounds();
            assert!(
                badge_bounds.right() <= row.right(),
                "{badge} is off the row"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn hover_buttons_leave_the_badges_readable(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", dir.path().join("shop.db").display());
        let (handle, explorer, _) = open(cx);
        // The failed one has a name longer than the row, and an environment.
        let mut config = ConnectionConfig::new(rowlens_core::DriverKind::Postgres);
        config.name = "a connection with a name much longer than the row".into();
        config.environment = rowlens_core::Environment::Production;
        let failed = ExplorerSlotState::Failed("connection refused".into());
        let broken = slot(cx, "broken", config, failed);
        let shop = connected(cx, "shop", &url, &["create table orders(id integer)"]);
        set_slots(cx, &explorer, vec![shop, broken], Some("shop"));
        let schema = node_id('s', &["shop", "", "main"]);
        wait_for(cx, handle, "the main schema", |cx| {
            row(cx, &explorer, &schema).is_some()
        });
        cx.update(|cx| explorer.update(cx, |e, cx| e.set_expanded(&schema, true, cx)));
        let group = node_id('g', &["shop", "", "main", ObjectKind::Table.key()]);
        wait_for(cx, handle, "the tables", |cx| {
            row(cx, &explorer, &group).is_some()
        });

        let ix = row(cx, &explorer, &group).unwrap();
        button_leaves_badge(cx, handle, ix, "row-new-table", "row-count");
        let ix = row(cx, &explorer, &node_id('C', &["broken"])).unwrap();
        button_leaves_badge(cx, handle, ix, "conn-connect", "conn-failed");
    }

    fn row(cx: &mut TestAppContext, explorer: &Entity<Explorer>, id: &str) -> Option<usize> {
        let id = SharedString::from(id.to_owned());
        cx.read_entity(explorer, |e, cx| e.tree.read(cx).index_of(&id))
    }

    fn take(log: &Log) -> Vec<String> {
        std::mem::take(&mut *log.borrow_mut())
    }

    fn slot(
        cx: &mut TestAppContext,
        id: &str,
        mut config: ConnectionConfig,
        state: ExplorerSlotState,
    ) -> ExplorerSlot {
        config.id = id.to_owned();
        if config.name.is_empty() {
            config.name = id.to_owned();
        }
        ExplorerSlot {
            id: id.to_owned(),
            config,
            state,
            databases: cx.update(|cx| cx.new(Databases::new)),
            adhoc: false,
        }
    }

    /// A connected slot on `url`, its first session open, after running `setup`.
    fn connected(cx: &mut TestAppContext, id: &str, url: &str, setup: &[&str]) -> ExplorerSlot {
        let config = ConnectionConfig::from_url(url).expect("url");
        let est =
            futures::executor::block_on(Source::establish(config.clone(), false)).expect("connect");
        for sql in setup {
            let (conn, sql) = (est.conn.clone(), (*sql).to_owned());
            futures::executor::block_on(crate::runtime::run(async move {
                let mut events = conn.execute(&sql, 100).await?;
                while let Some(event) = events.next().await {
                    event?;
                }
                Ok(())
            }))
            .expect("setup");
        }
        let slot = slot(
            cx,
            id,
            config,
            ExplorerSlotState::Connected {
                version: est.version.clone(),
            },
        );
        cx.update(|cx| {
            slot.databases
                .update(cx, |d, cx| d.set_source(Some((est.source, est.conn)), cx))
        });
        slot
    }

    fn set_slots(
        cx: &mut TestAppContext,
        explorer: &Entity<Explorer>,
        slots: Vec<ExplorerSlot>,
        active: Option<&str>,
    ) {
        let active = active.map(str::to_owned);
        cx.update(|cx| explorer.update(cx, |e, cx| e.set_slots(slots, active, cx)));
    }

    #[gpui_kit::test]
    fn empty_state_and_toolbar_add_connections(cx: &mut TestAppContext) {
        let (handle, _, log) = open(cx);
        frame(cx, handle);
        click(cx, handle, "explorer-empty-new");
        click(cx, handle, "explorer-empty-import");
        click(cx, handle, "explorer-new-connection");
        assert_eq!(take(&log), ["manage", "import", "manage"]);
    }

    /// EXP-09: a connection file that cannot be read is an error, not an
    /// empty list that invites the user to start over.
    #[gpui_kit::test]
    fn an_unreadable_connection_file_is_not_an_empty_list(cx: &mut TestAppContext) {
        let (handle, explorer, log) = open(cx);
        cx.update(|cx| explorer.update(cx, |e, cx| e.set_load_error(Some("bad".into()), cx)));
        frame(cx, handle);
        let has = |cx: &mut TestAppContext, id: &'static str| {
            cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
                .unwrap()
        };
        assert!(!has(cx, "explorer-empty-new"), "looks like a first start");
        assert!(has(cx, "explorer-load-retry"), "no way to try again");
        click(cx, handle, "explorer-load-retry");
        click(cx, handle, "explorer-load-show");
        assert_eq!(take(&log), ["reload", "show file"]);

        cx.update(|cx| explorer.update(cx, |e, cx| e.set_load_error(None, cx)));
        frame(cx, handle);
        assert!(has(cx, "explorer-empty-new"));
    }

    /// EXP-05: a button that shows only an icon is announced by its tooltip.
    #[gpui_kit::test]
    fn icon_buttons_have_a_name(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt as _;
        let (handle, _, _) = open(cx);
        frame(cx, handle);
        cx.update_window(handle.into(), |_, window, _| {
            for name in ["New connection…", "Collapse all"] {
                assert!(window.try_find_by_label(name).is_some(), "no {name:?}");
            }
        })
        .unwrap();
    }

    /// Refresh on a database (which names no schema) reads its tables again.
    #[gpui_kit::test]
    fn refreshing_a_database_finds_new_tables(cx: &mut TestAppContext) {
        let (handle, explorer, _) = open(cx);
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", dir.path().join("r.db").display());
        let slot = connected(cx, "c", &url, &["CREATE TABLE one (id INTEGER)"]);
        let databases = slot.databases.clone();
        set_slots(cx, &explorer, vec![slot], Some("c"));
        let tables = move |cx: &mut TestAppContext| -> usize {
            cx.update(|cx| {
                let meta = databases.read(cx).default_metadata();
                let catalog = meta.read(cx).catalog();
                catalog
                    .schemas
                    .iter()
                    .filter_map(|s| s.tables.as_ref())
                    .map(Vec::len)
                    .sum()
            })
        };
        wait_for(cx, handle, "the first table", |cx| tables(cx) == 1);
        connected(cx, "other", &url, &["CREATE TABLE two (id INTEGER)"]);
        cx.update(|cx| explorer.update(cx, |e, cx| e.refresh_schema("c", "main", "", cx)));
        wait_for(cx, handle, "the new table", |cx| tables(cx) == 2);
    }

    #[gpui_kit::test]
    fn a_disconnected_or_failed_row_connects_from_its_hover_button(cx: &mut TestAppContext) {
        let (handle, explorer, log) = open(cx);
        let mut grouped = ConnectionConfig::new(rowlens_core::DriverKind::Postgres);
        grouped.group = Some("Local".into());
        let off = slot(cx, "off", grouped, ExplorerSlotState::Disconnected);
        let broken = slot(
            cx,
            "broken",
            ConnectionConfig::new(rowlens_core::DriverKind::Postgres),
            ExplorerSlotState::Failed("connection refused".into()),
        );
        set_slots(cx, &explorer, vec![off, broken], None);
        frame(cx, handle);
        // The folder, then its connection, then the ungrouped one.
        assert_eq!(row(cx, &explorer, &node_id('F', &["Local"])), Some(0));
        let off_ix = row(cx, &explorer, &node_id('C', &["off"])).expect("row");
        let broken_ix = row(cx, &explorer, &node_id('C', &["broken"])).expect("row");
        click_on_row(cx, handle, off_ix, ("conn-connect", off_ix));
        click_on_row(cx, handle, broken_ix, ("conn-connect", broken_ix));
        assert_eq!(take(&log), ["connect off", "connect broken"]);
        // A connected-only button is not there.
        cx.update_window(handle.into(), |_, window, _| {
            assert!(window.try_find(("conn-disconnect", off_ix)).is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn sqlite_rows_act_from_their_hover_buttons_and_search(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shop.db");
        let (handle, explorer, log) = open(cx);
        let url = format!("sqlite://{}", path.display());
        let shop = connected(
            cx,
            "shop",
            &url,
            &[
                "create table customers(id integer primary key, name text)",
                "create table orders(id integer primary key, customer_id int, total real)",
                "create view v_orders as select * from orders",
            ],
        );
        set_slots(cx, &explorer, vec![shop], Some("shop"));
        let schema = node_id('s', &["shop", "", "main"]);
        wait_for(cx, handle, "the main schema", |cx| {
            row(cx, &explorer, &schema).is_some()
        });
        cx.update(|cx| explorer.update(cx, |e, cx| e.set_expanded(&schema, true, cx)));
        let orders = node_id('t', &["shop", "", "main", "orders"]);
        wait_for(cx, handle, "the tables", |cx| {
            row(cx, &explorer, &orders).is_some()
        });
        take(&log);

        // Connection: new console, disconnect.
        click_on_row(cx, handle, 0, ("conn-console", 0usize));
        click_on_row(cx, handle, 0, ("conn-disconnect", 0usize));
        assert_eq!(take(&log), ["console shop -", "disconnect shop"]);

        // A table opens from its button, without the row's own click.
        let ix = row(cx, &explorer, &orders).unwrap();
        click_on_row(cx, handle, ix, ("row-open", ix));
        assert_eq!(take(&log), ["open orders"]);

        // Its arrow unfolds the columns, and does not select the table.
        wait_for(cx, handle, "the columns of orders", |cx| {
            let id = SharedString::from(orders.clone());
            cx.read_entity(&explorer, |e, cx| {
                let tree = e.tree.read(cx);
                tree.index_of(&id)
                    .and_then(|ix| tree.entry(ix))
                    .is_some_and(|entry| entry.is_folder())
            })
        });
        let ix = row(cx, &explorer, &orders).unwrap();
        let depth = cx.read_entity(&explorer, |e, cx| {
            e.tree.read(cx).entry(ix).unwrap().depth()
        });
        // The arrow is the first slot after the row's indent.
        let arrow = gpui_kit::point(super::row_indent(depth) + px(super::INDENT / 2.), px(12.));
        cx.update_window(handle.into(), |_, window, cx| {
            window.click_at(("explorer-row", ix), arrow, cx)
        })
        .unwrap();
        frame(cx, handle);
        assert!(cx.read_entity(&explorer, |e, _| e.expanded.contains(&orders)));
        let column = node_id('k', &["shop", "", "main", "orders", "id"]);
        assert!(row(cx, &explorer, &column).is_some(), "columns are listed");
        assert_eq!(take(&log), Vec::<String>::new());

        // The Tables group makes a new table.
        let group = node_id('g', &["shop", "", "main", ObjectKind::Table.key()]);
        let gix = row(cx, &explorer, &group).unwrap();
        click_on_row(cx, handle, gix, ("row-new-table", gix));
        assert_eq!(take(&log), ["new table in main"]);

        // Search: two matches, highlighted; Enter opens the first.
        cx.update_window(handle.into(), |_, window, cx| {
            explorer.update(cx, |e, cx| {
                e.focus_search(window, cx);
                e.search.update(cx, |s, cx| s.set_value("ord", window, cx));
            })
        })
        .unwrap();
        frame(cx, handle);
        let (count, hit) = cx.read_entity(&explorer, |e, _| (e.match_count, e.hit_id.clone()));
        assert_eq!(count, 2, "orders and v_orders");
        assert_eq!(hit.as_deref(), Some(orders.as_str()));
        cx.update_window(handle.into(), |_, window, cx| window.press("enter", cx))
            .unwrap();
        frame(cx, handle);
        assert_eq!(take(&log), ["open orders"]);
        drop(dir);
    }

    /// PostgreSQL with every database listed: a database's hover button, the
    /// database filter and its "N hidden — Show all" row.
    #[gpui_kit::test]
    fn postgres_databases_filter_and_console(cx: &mut TestAppContext) {
        let Ok(url) = std::env::var("ROWLENS_TEST_PG_URL") else {
            eprintln!("skipping: ROWLENS_TEST_PG_URL is not set");
            return;
        };
        let (handle, explorer, log) = open(cx);
        let pg = connected(cx, "pg", &url, &[]);
        let databases = pg.databases.clone();
        set_slots(cx, &explorer, vec![pg], Some("pg"));
        wait_for(cx, handle, "the database list", |cx| {
            cx.read_entity(&databases, |d, _| d.names().len() > 1)
        });
        let names: Vec<String> = cx.read_entity(&databases, |d, _| d.names().to_vec());
        let other = names
            .iter()
            .find(|n| n.as_str() == "postgres")
            .cloned()
            .unwrap_or_else(|| names[0].clone());
        let db_row = node_id('d', &["pg", &other]);
        wait_for(cx, handle, "the database rows", |cx| {
            row(cx, &explorer, &db_row).is_some()
        });
        take(&log);

        // The number of databases stays readable beside the buttons.
        let conn_ix = row(cx, &explorer, &node_id('C', &["pg"])).unwrap();
        button_leaves_badge(cx, handle, conn_ix, "conn-disconnect", "row-count");

        let ix = row(cx, &explorer, &db_row).unwrap();
        click_on_row(cx, handle, ix, ("row-console", ix));
        assert_eq!(take(&log), [format!("console pg {other}")]);

        // Hide it: it leaves the tree and a "1 hidden" row appears.
        cx.update(|cx| explorer.update(cx, |e, cx| e.toggle_db_visible("pg", &other, &names, cx)));
        frame(cx, handle);
        assert!(row(cx, &explorer, &db_row).is_none());
        let hidden = node_id('H', &["pg"]);
        let hix = row(cx, &explorer, &hidden).expect("the hidden row");
        let label = cx.read_entity(&explorer, |e, cx| {
            e.tree.read(cx).entry(hix).unwrap().item().label.clone()
        });
        assert_eq!(label.as_ref(), "1 hidden — Show all");
        // Clicking it lists every database again.
        click(cx, handle, hix);
        assert!(row(cx, &explorer, &db_row).is_some());
        assert!(row(cx, &explorer, &hidden).is_none());
    }
}
