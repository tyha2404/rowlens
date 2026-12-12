//! Left panel: multi-connection and multi-database tree, modeled after
//! DataGrip's Database Explorer with Rowlens environment badges and inline
//! connection actions.
//!
//! Top-level items are saved (and ad-hoc) connections, optionally grouped by
//! `ConnectionConfig::group`. Connected entries expand lazily into
//! `Database → Schema → Object group → Object → Columns`.
//!
//! A schema's objects are fetched the first time it is expanded (or when a
//! focused database's default schema auto-opens). Only expanded nodes get real
//! children, so huge servers stay cheap to rebuild.

use std::collections::{BTreeMap, HashMap, HashSet};

use gpui_kit::assets::IconName;
use gpui_kit::component::IndexPath;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::searchable_list::{
    SearchableListDelegate, SearchableListItem, group_header,
};
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectGroup, SelectState};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tree::{TreeEvent, TreeItem, TreeState, tree};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::{DriverKind, Environment};
use rowlens_meta::Partitioning;
use rowlens_sql::TableMeta;

use crate::connections::{environment_color, environment_tag};
use crate::databases::Databases;
use crate::focus::FocusMap;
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
    /// The user picked a database to work in (the active console follows).
    Focus { conn_id: String, database: String },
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

type DatabaseSelect = SelectState<FocusItems>;

/// The focus picker's list is wider than the explorer is narrow.
const FOCUS_MENU_WIDTH: f32 = 280.;

/// A row of the focus picker: one database (or "All databases") of one
/// connection. Rows are grouped by connection.
#[derive(Clone)]
struct FocusChoice {
    /// `(connection id, database)`; `None`: every database.
    value: (String, Option<String>),
    /// What the row shows.
    label: SharedString,
    connection: SharedString,
    /// `connection · label`: what assistive technology reads, and what the
    /// search matches (so typing a connection name finds its databases).
    title: SharedString,
    kind: DriverKind,
    product: rowlens_core::Product,
    environment: Environment,
    /// The connection's default database.
    is_default: bool,
}

impl FocusChoice {
    fn new(slot: &ExplorerSlot, database: Option<&str>, default: Option<&str>) -> Self {
        let connection = slot.config.display_name();
        let label: SharedString = database.unwrap_or("All databases").to_owned().into();
        Self {
            value: (slot.id.clone(), database.map(str::to_owned)),
            title: format!("{connection} · {label}").into(),
            connection: connection.into(),
            label,
            kind: slot.config.kind,
            product: slot.config.product(),
            environment: slot.config.environment,
            is_default: database.is_some() && database == default,
        }
    }

    /// Databases are schemas on MySQL: the tree shows them as such.
    fn database_icon(&self) -> Icon {
        match self.kind {
            DriverKind::MySql => Icon::new(icons::SCHEMA),
            _ => Icon::new(icons::DATABASE),
        }
    }
}

impl SearchableListItem for FocusChoice {
    type Value = (String, Option<String>);

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    /// `[driver] connection › database` in the closed picker.
    fn display_title(&self) -> Option<AnyElement> {
        Some(
            h_flex()
                .min_w_0()
                .gap_1p5()
                .child(
                    crate::assets::product_icon(self.product)
                        .small()
                        .flex_shrink_0(),
                )
                .child(
                    // A long connection name shrinks (ellipsis) so the database
                    // behind it always keeps room to show.
                    div()
                        .min_w_0()
                        .max_w(px(110.))
                        .truncate()
                        .opacity(0.7)
                        .child(self.connection.clone()),
                )
                .child(
                    Icon::new(IconName::ChevronRight)
                        .xsmall()
                        .flex_shrink_0()
                        .opacity(0.5),
                )
                .child(
                    div()
                        .min_w(px(64.))
                        .truncate()
                        .when(self.value.1.is_some(), |this| this.font_medium())
                        .when(self.value.1.is_none(), |this| this.opacity(0.7))
                        .child(self.label.clone()),
                )
                .into_any_element(),
        )
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let icon = match self.value.1 {
            None => Icon::new(icons::ALL_DATABASES).text_color(muted),
            Some(_) => self
                .database_icon()
                .text_color(icons::Tint::Database.color(cx)),
        };
        h_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(icon.small().flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.label.clone()),
            )
            .when(self.is_default, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted)
                        .child("default"),
                )
            })
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

/// The focus picker's rows, grouped by connection; each group is headed by
/// the connection's driver icon, name and environment badge.
struct FocusItems(SearchableVec<SelectGroup<FocusChoice>>);

impl SearchableListDelegate for FocusItems {
    type Item = FocusChoice;

    fn sections_count(&self, cx: &App) -> usize {
        self.0.sections_count(cx)
    }

    fn items_count(&self, section: usize) -> usize {
        self.0.items_count(section)
    }

    fn item(&self, ix: IndexPath) -> Option<&FocusChoice> {
        self.0.item(ix)
    }

    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where
        FocusChoice: SearchableListItem<Value = V>,
        V: PartialEq,
    {
        self.0.position(value)
    }

    fn perform_search(&mut self, query: &str, window: &mut Window, cx: &mut App) -> Task<()> {
        self.0.perform_search(query, window, cx)
    }

    fn render_section_header(
        &self,
        section: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let first = self.0.item(IndexPath::default().section(section))?;
        Some(
            group_header(section, cx)
                .child(crate::assets::product_icon(first.product).xsmall())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(first.connection.clone()),
                )
                .children(environment_tag(first.environment, cx))
                .into_any_element(),
        )
    }
}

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

fn collect_ids(items: &[TreeItem], out: &mut HashSet<String>) {
    for item in items {
        out.insert(item.id.to_string());
        collect_ids(&item.children, out);
    }
}

fn first_hit(items: &[TreeItem]) -> Option<Hit> {
    for item in items {
        let parts: Vec<&str> = item.id.split(SEP).collect();
        match parts.as_slice() {
            ["t" | "v" | "m", conn_id, db, schema, table] => {
                return Some(Hit::Table {
                    conn_id: (*conn_id).to_string(),
                    database: (!db.is_empty()).then(|| (*db).to_string()),
                    schema: (*schema).to_string(),
                    table: (*table).to_string(),
                });
            }
            ["x", conn_id, name] | ["X", conn_id, name] => {
                return Some(Hit::Database {
                    conn_id: (*conn_id).to_string(),
                    database: (*name).to_string(),
                });
            }
            ["C", conn_id] if item.children.is_empty() => {
                return Some(Hit::Connection((*conn_id).to_string()));
            }
            _ => {}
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
    /// `(conn_id, key)` whose default schema was opened once after focusing.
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
    db_select: Entity<DatabaseSelect>,
    /// The database of the active console (`None`: the connection's default).
    active_db: Option<String>,
    /// `schema.table` of the active console, if any.
    active_table: Option<String>,
    /// Per-connection database visibility filter (absent = show all).
    visible_dbs: HashMap<String, HashSet<String>>,
    /// The database each connection's tree is narrowed to.
    focus: FocusMap,
    /// The picker and the search placeholder need refreshing (done in `render`).
    picker_dirty: bool,
    /// What Enter in the search box opens.
    hit: Option<Hit>,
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search…"));
        let db_select = cx.new(|cx| {
            SelectState::new(FocusItems(SearchableVec::new(Vec::new())), None, window, cx)
                .searchable(true)
        });
        let subscriptions = vec![
            crate::live_input::on_text_change(&search, window, cx, |this, _, _, cx| {
                this.rebuild(cx)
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
            cx.subscribe_in(
                &db_select,
                window,
                |this, _, event: &SelectEvent<FocusItems>, window, cx| {
                    let SelectEvent::Confirm(Some((conn_id, database))) = event else {
                        return;
                    };
                    match database.clone() {
                        Some(db) => this.pick(conn_id.clone(), db, window, cx),
                        None => this.show_all_of(conn_id.clone(), cx),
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
            db_select,
            active_db: None,
            active_table: None,
            visible_dbs: HashMap::new(),
            focus: {
                let mut focus = FocusMap::default();
                focus.load(crate::settings::settings(cx).focus.clone());
                focus
            },
            picker_dirty: true,
            hit: None,
            _subscriptions: subscriptions,
        }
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
                    this.picker_dirty = true;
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
        // A connection that just connected goes back to the database it was on.
        for slot in slots.iter().filter(|s| s.is_connected()) {
            self.focus.restore(&slot.id);
        }
        self.slots = slots;
        if self.active_conn != active_conn {
            self.active_conn = active_conn;
        }
        self.picker_dirty = true;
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
        self.focus.forget(conn_id);
        self.picker_dirty = true;
        self.rebuild(cx);
    }

    /// Keep the remembered focus of saved connections in `settings.toml`.
    fn persist_focus(&self, cx: &mut Context<Self>) {
        let remembered: std::collections::BTreeMap<String, String> = self
            .focus
            .remembered()
            .iter()
            .filter(|(id, _)| !id.starts_with("adhoc:"))
            .map(|(id, db)| (id.clone(), db.clone()))
            .collect();
        if crate::settings::settings(cx).focus == remembered {
            return;
        }
        let mut current = crate::settings::settings(cx).clone();
        current.focus = remembered;
        cx.set_global(crate::settings::AppSettings(current));
        crate::settings::save_in_background(cx);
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
        self.focus.rename(old, new);
        self.persist_focus(cx);
        self.picker_dirty = true;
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
        if let Some(id) = &conn_id {
            self.focus.follow(id, database.clone());
            self.persist_focus(cx);
        }
        self.active_conn = conn_id;
        self.active_db = database;
        self.active_table = table;
        self.picker_dirty = true;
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
            ("d", ["d", conn_id, db]) => {
                *conn_id == active_conn && self.active_db.as_deref() == Some(*db)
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

    /// The database `conn_id`'s tree is narrowed to, if any. Every
    /// connection has its own, whether or not it is the active one.
    pub fn focus_for(&self, conn_id: &str, cx: &App) -> Option<String> {
        let slot = self.slot(conn_id)?;
        if !slot.is_connected() {
            return None;
        }
        let d = slot.databases.read(cx);
        if !d.switchable() {
            return None;
        }
        self.focus.resolve(conn_id, d.names(), d.default_name())
    }

    /// Connected sources whose tree can be narrowed to one database.
    fn focusable_slots<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a ExplorerSlot> + 'a {
        self.slots
            .iter()
            .filter(move |s| s.is_connected() && s.databases.read(cx).switchable())
    }

    /// The user picked `database` on `conn_id`.
    fn pick(
        &mut self,
        conn_id: String,
        database: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_conn = Some(conn_id.clone());
        self.focus.pick(&conn_id, database.clone());
        self.persist_focus(cx);
        self.picker_dirty = true;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        cx.emit(ExplorerEvent::Focus { conn_id, database });
        self.rebuild(cx);
    }

    /// The user asked to see every database of `conn_id` again.
    fn show_all_of(&mut self, conn_id: String, cx: &mut Context<Self>) {
        self.focus.show_all(&conn_id);
        self.persist_focus(cx);
        self.picker_dirty = true;
        if self.active_conn.as_deref() != Some(conn_id.as_str()) {
            self.active_conn = Some(conn_id.clone());
            cx.emit(ExplorerEvent::SelectConnection(conn_id));
        }
        self.rebuild(cx);
    }

    /// Enter in the search box: open the first table found, focus a database,
    /// or connect to a matching connection.
    fn open_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.hit.clone() {
            Some(Hit::Table {
                conn_id,
                database,
                schema,
                table,
            }) => self.open_table(conn_id, database, schema, table, window, cx),
            Some(Hit::Database { conn_id, database }) => self.pick(conn_id, database, window, cx),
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let elsewhere = database.is_some() && database != self.focus_for(&conn_id, cx);
        if elsewhere {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
            self.rebuild(cx);
        }
        cx.emit(ExplorerEvent::OpenTable {
            conn_id,
            database,
            schema,
            table,
        });
    }

    /// Bring the picker's choices, its selection and the search placeholder up to date.
    ///
    /// The picker lists the databases of every connected source, grouped
    /// by connection; it shows the active connection's focus.
    fn sync_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_dirty = false;
        let groups: Vec<SelectGroup<FocusChoice>> = self
            .focusable_slots(cx)
            .map(|slot| {
                let d = slot.databases.read(cx);
                let default = d.default_name();
                SelectGroup::new(slot.config.display_name())
                    .item(FocusChoice::new(slot, None, default))
                    .items(
                        d.names()
                            .iter()
                            .map(|n| FocusChoice::new(slot, Some(n), default)),
                    )
            })
            .collect();
        let active = self.active_slot().cloned();
        let (selected, placeholder) = match active {
            Some(slot) if slot.is_connected() => {
                let focus = self.focus_for(&slot.id, cx);
                let d = slot.databases.read(cx);
                let selected = d.switchable().then(|| (slot.id.clone(), focus.clone()));
                let placeholder = match focus {
                    Some(name) => format!("Search {name} or connections…"),
                    None if !d.switchable() => "Search connections, schemas, tables…".to_owned(),
                    None => "Search connections, databases, tables…".to_owned(),
                };
                (selected, placeholder)
            }
            _ => (None, "Search connections and tables…".to_owned()),
        };
        self.db_select.update(cx, |s, cx| {
            s.set_items(FocusItems(SearchableVec::new(groups)), window, cx);
            match &selected {
                Some(value) => s.set_selected_value(value, window, cx),
                None => s.set_selected_index(None, window, cx),
            }
        });
        self.search
            .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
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

    /// Open `schema` of `db` the first time `key` is focused.
    fn auto_open(&mut self, conn_id: &str, key: &str, db: &str, schema: Option<String>) {
        if let Some(schema) = schema {
            let dedup = format!("{conn_id}{SEP}{key}");
            if self.auto_opened.insert(dedup) {
                self.open_schema(conn_id, db, &schema);
            }
        }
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
        self.hit = if searching { first_hit(&items) } else { None };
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
        let focus = self.focus_for(conn_id, cx);
        let mut items = Vec::new();

        match (multi, focus) {
            // Focused PostgreSQL database: database node at the top with its schemas.
            (true, Some(db)) => {
                if let Some(meta) = self.metadata(conn_id, &db, cx) {
                    let default_schema = meta.read(cx).catalog().default_schema.clone();
                    self.auto_open(conn_id, &db, &db, default_schema);
                    let id = node_id('d', &[conn_id, &db]);
                    if self.auto_opened.insert(format!("db-focus:{conn_id}:{db}")) {
                        self.expanded.insert(id.clone());
                    }
                    let open = searching || self.expanded.contains(&id);
                    let label = if Some(&db) == default.as_ref() {
                        format!("{db}  (default)")
                    } else {
                        db.clone()
                    };
                    let schemas =
                        self.schema_nodes(conn_id, driver, &db, &meta, None, m, true, reload, cx);
                    if !schemas.is_empty() || !searching || m.container(&db) {
                        items.push(TreeItem::new(id, label).expanded(open).children(schemas));
                    }
                    if searching {
                        let others = self.other_databases(
                            conn_id,
                            driver,
                            &slot.databases,
                            &db,
                            &names,
                            m,
                            cx,
                        );
                        items.extend(others);
                    }
                }
            }
            // Focused MySQL database (a schema of the shared catalog).
            (false, Some(schema)) => {
                let meta = slot.databases.read(cx).default_metadata();
                self.watch(conn_id, "", &meta, cx);
                self.auto_open(conn_id, &schema, "", Some(schema.clone()));
                items = self.schema_nodes(
                    conn_id,
                    driver,
                    "",
                    &meta,
                    Some(&schema),
                    m,
                    true,
                    reload,
                    cx,
                );
                if searching {
                    let others =
                        self.other_schemas(conn_id, &slot.databases, &meta, &schema, m, cx);
                    items.extend(others);
                }
            }
            // Every database of a PostgreSQL server.
            (true, None) => {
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
            }
            // One database (its schemas), or every MySQL database.
            (false, None) => {
                let meta = slot.databases.read(cx).default_metadata();
                self.watch(conn_id, "", &meta, cx);
                items = self.schema_nodes(conn_id, driver, "", &meta, None, m, single, reload, cx);
            }
        }
        items
    }

    fn others_header(conn_id: &str, text: &str) -> TreeItem {
        TreeItem::new(node_id('h', &[conn_id, "others"]), text.to_owned()).disabled(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn other_databases(
        &self,
        conn_id: &str,
        driver: DriverKind,
        databases: &Entity<Databases>,
        focus: &str,
        names: &[String],
        m: &Matcher,
        cx: &App,
    ) -> Vec<TreeItem> {
        let mut found = Vec::new();
        let mut unused = Vec::new();
        for name in names.iter().filter(|n| n.as_str() != focus) {
            let tables = match databases.read(cx).existing(Some(name)) {
                Some(meta) => self.schema_nodes(
                    conn_id,
                    driver,
                    name,
                    &meta,
                    None,
                    m,
                    false,
                    &mut unused,
                    cx,
                ),
                None => Vec::new(),
            };
            if !tables.is_empty() {
                found.push(
                    TreeItem::new(node_id('d', &[conn_id, name]), name.clone())
                        .expanded(true)
                        .children(tables),
                );
            } else if m.container(name) {
                found.push(TreeItem::new(node_id('x', &[conn_id, name]), name.clone()));
            }
        }
        if !found.is_empty() {
            found.insert(0, Self::others_header(conn_id, "In other databases"));
        }
        found
    }

    fn other_schemas(
        &self,
        conn_id: &str,
        databases: &Entity<Databases>,
        meta: &Entity<Metadata>,
        focus: &str,
        m: &Matcher,
        cx: &App,
    ) -> Vec<TreeItem> {
        let names: HashSet<String> = databases.read(cx).names().iter().cloned().collect();
        let catalog = meta.read(cx).catalog();
        let mut found = Vec::new();
        for schema in &catalog.schemas {
            let s = schema.name.as_str();
            if s == focus || !names.contains(s) {
                continue;
            }
            let tables =
                self.table_nodes(conn_id, "", s, schema.tables.as_deref().unwrap_or(&[]), m);
            if !tables.is_empty() {
                found.push(
                    TreeItem::new(node_id('s', &[conn_id, "", s]), s.to_owned())
                        .expanded(true)
                        .children(tables),
                );
            } else if m.container(s) {
                found.push(TreeItem::new(node_id('X', &[conn_id, s]), s.to_owned()));
            }
        }
        if !found.is_empty() {
            found.insert(0, Self::others_header(conn_id, "In other databases"));
        }
        found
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
            meta.update(cx, |m, cx| m.refresh_schema(&schema, cx));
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
            menu = menu.submenu(title, window, cx, move |mut sub, _, _| {
                let exp_all = exp.clone();
                let cid_all = cid.clone();
                sub = sub
                    .item(
                        PopupMenuItem::new("Show all databases")
                            .checked(visible_set.is_none())
                            .on_click(move |_, _, cx| {
                                exp_all
                                    .update(cx, |e, cx| e.show_all_dbs(&cid_all, cx))
                                    .ok();
                            }),
                    )
                    .separator();
                for name in &db_names {
                    let is_shown = visible_set.as_ref().is_none_or(|s| s.contains(name));
                    let exp_db = exp.clone();
                    let cid_db = cid.clone();
                    let db_name = name.clone();
                    let all = db_names.clone();
                    sub = sub.item(PopupMenuItem::new(name.clone()).checked(is_shown).on_click(
                        move |_, _, cx| {
                            exp_db
                                .update(cx, |e, cx| {
                                    e.toggle_db_visible(&cid_db, &db_name, &all, cx)
                                })
                                .ok();
                        },
                    ));
                }
                sub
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
            let all_dbs = explorer
                .read_with(cx, |e, cx| {
                    e.slot(&conn_id)
                        .map(|s| s.databases.read(cx).names().to_vec())
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            let can_hide = all_dbs.len() > 1 && target_db.is_some();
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

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.picker_dirty {
            self.sync_picker(window, cx);
        }
        let explorer = cx.entity().downgrade();
        let tree_menu_explorer = explorer.clone();
        let muted = cx.theme().muted_foreground;
        let connected_count = self.slots.iter().filter(|s| s.is_connected()).count();
        let switchable = self.focusable_slots(cx).next().is_some();
        let empty_msg: Option<SharedString> = if self.slots.is_empty() {
            Some("No saved connections. Click Connections to add one.".into())
        } else {
            None
        };

        v_flex()
            .size_full()
            .min_w_0()
            .child(
                h_flex()
                    .pl_3()
                    .pr_1()
                    .py_1()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .child(div().flex_1().child("DATABASE EXPLORER"))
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
                    ),
            )
            // What the tree is narrowed to: `[driver] connection › database`,
            // a picker over every connected source's databases.
            .when(switchable, |this| {
                this.child(
                    div().px_2().pb_1().min_w_0().child(
                        crate::pick::select(&self.db_select)
                            .menu_width(px(FOCUS_MENU_WIDTH))
                            .placeholder("Focus a database…")
                            .search_placeholder("Find a connection or database…"),
                    ),
                )
            })
            .when(!self.slots.is_empty(), |this| {
                this.child(
                    div().px_2().pb_1().child(
                        Input::new(&self.search)
                            .small()
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Search).small().text_color(muted)),
                    ),
                )
            })
            .when_some(empty_msg, |this, msg| {
                this.child(div().px_3().py_1().text_sm().text_color(muted).child(msg))
            })
            .child(
                div().flex_1().min_h_0().child(
                    tree(&self.tree, move |ix, entry, selected, _, cx| {
                        let item = entry.item();
                        let id = item.id.to_string();
                        let parts: Vec<&str> = id.split(SEP).collect();
                        let tag = parts.first().copied().unwrap_or_default();

                        // Connection row: custom Rowlens styling (driver icon, env dot, badges, hover actions).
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
                                return render_connection_row(
                                    ix,
                                    &slot,
                                    selected,
                                    active_conn,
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
                        let part_explorer = explorer.clone();
                        let jump = match parts.as_slice() {
                            ["x" | "X", conn_id, name] => {
                                Some(((*conn_id).to_string(), (*name).to_string()))
                            }
                            _ => None,
                        };
                        let focus_target = match parts.as_slice() {
                            ["d", conn_id, db] => {
                                let show_focus = explorer
                                    .read_with(cx, |e, cx| {
                                        e.slot(conn_id)
                                            .is_some_and(|s| s.databases.read(cx).switchable())
                                            && e.focus_for(conn_id, cx).is_none()
                                    })
                                    .unwrap_or(false);
                                show_focus.then(|| ((*conn_id).to_string(), (*db).to_string()))
                            }
                            _ => None,
                        };
                        let is_active = explorer
                            .read_with(cx, |e, _| e.is_active_node(tag, &parts))
                            .unwrap_or(false);
                        let explorer = explorer.clone();
                        let focus_explorer = explorer.clone();
                        let header = tag == "h";

                        // Table-like rows: an arrow (only) unfolds them. A
                        // partition partitioned again unfolds the same way.
                        let relation = matches!(tag, "t" | "v" | "m" | "a");
                        let unfold = (relation && entry.is_folder())
                            .then(|| (id.clone(), entry.is_expanded()));
                        let select_explorer = explorer.clone();
                        let unfold_explorer = explorer.clone();

                        // Rows that just appeared (an expanded node's children,
                        // freshly loaded objects) fade in.
                        let reveal_key = explorer
                            .read_with(cx, |e, _| e.reveal_key(&id))
                            .unwrap_or_default();
                        ListItem::new(ix)
                            .group("explorer-row")
                            .selected(selected && !is_active)
                            .when(is_active, |this| this.bg(cx.theme().primary.opacity(0.14)))
                            .pl(px(12.) + px(16.) * entry.depth() as f32
                                - if relation { px(16.) } else { px(0.) })
                            .child(crate::motion::reveal(
                                reveal_key,
                                h_flex()
                                    .gap_2()
                                    .min_w_0()
                                    .text_sm()
                                    .when(entry.is_disabled(), |this| {
                                        this.text_color(cx.theme().muted_foreground)
                                    })
                                    .when(is_active, |this| {
                                        this.font_semibold().text_color(cx.theme().foreground)
                                    })
                                    .when(header, |this| this.mt_2().text_xs().font_semibold())
                                    .when(relation, |this| {
                                        this.child(
                                            div()
                                                .id(("unfold", ix))
                                                .w(px(14.))
                                                .flex_shrink_0()
                                                .when_some(unfold.clone(), |this, (id, open)| {
                                                    this.cursor_pointer()
                                                                .child(
                                                                    Icon::new(if open {
                                                                        IconName::ChevronDown
                                                                    } else {
                                                                        IconName::ChevronRight
                                                                    })
                                                                    .xsmall()
                                                                    .text_color(
                                                                        cx.theme().muted_foreground,
                                                                    ),
                                                                )
                                                                .on_click(move |_, _, cx| {
                                                                    cx.stop_propagation();
                                                                    unfold_explorer
                                                                        .update(cx, |e, cx| {
                                                                            e.set_expanded(
                                                                                &id, !open, cx,
                                                                            )
                                                                        })
                                                                        .ok();
                                                                })
                                                }),
                                        )
                                    })
                                    .when(tag == "l", |this| {
                                        this.child(
                                            Spinner::new()
                                                .xsmall()
                                                .color(cx.theme().muted_foreground),
                                        )
                                    })
                                    .when_some(icon, |this, icon| {
                                        this.child(Icon::new(icon).small().text_color(
                                            match (is_active, tint) {
                                                (true, _) => cx.theme().primary,
                                                (false, Some(t)) => t.color(cx),
                                                (false, None) => cx.theme().muted_foreground,
                                            },
                                        ))
                                    })
                                    .child({
                                        // "name  detail" (a column's type, a
                                        // trigger's table, a routine's
                                        // signature): the detail is muted.
                                        let label = item.label.clone();
                                        let split = match tag {
                                            "c" | "k" | "a" | "r" | "P" => label
                                                .split_once("  ")
                                                .map(|(n, d)| (n.to_owned(), d.to_owned())),
                                            // A routine's signature after its name.
                                            "f" => label.find('(').filter(|&i| i > 0).map(|i| {
                                                (label[..i].to_owned(), label[i..].to_owned())
                                            }),
                                            _ => None,
                                        };
                                        let muted = cx.theme().muted_foreground;
                                        match split {
                                            Some((name, detail)) => h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_2()
                                                .child(div().flex_shrink_0().child(name))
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
                                                .child(label)
                                                .into_any_element(),
                                        }
                                    })
                                    .when(tag == "l", |this| {
                                        this.child(
                                            Skeleton::new().w(px(64.)).h(px(10.)).rounded_sm(),
                                        )
                                    })
                                    .when(jump.is_some(), |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Focus"),
                                        )
                                    })
                                    .when_some(focus_target, |this, (cid, db)| {
                                        this.child(
                                            div()
                                                .invisible()
                                                .group_hover("explorer-row", |s| s.visible())
                                                .child(
                                                    Button::new(("focus-db", ix))
                                                        .cursor_pointer()
                                                        .xsmall()
                                                        .ghost()
                                                        .icon(IconName::Crosshair)
                                                        .tooltip("Work in this database only")
                                                        .on_click(move |_, window, cx| {
                                                            cx.stop_propagation();
                                                            focus_explorer
                                                                .update(cx, |e, cx| {
                                                                    e.pick(
                                                                        cid.clone(),
                                                                        db.clone(),
                                                                        window,
                                                                        cx,
                                                                    )
                                                                })
                                                                .ok();
                                                        }),
                                                ),
                                        )
                                    }),
                            ))
                            .when_some(target, |this, (conn_id, database, schema, table)| {
                                this.cursor_pointer().on_click(move |event, window, cx| {
                                    if event.click_count() == 1 {
                                        explorer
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
                                        explorer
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
                            .when_some(jump, |this, (conn_id, name)| {
                                this.cursor_pointer().on_click(move |_, window, cx| {
                                    select_explorer
                                        .update(cx, |e, cx| {
                                            e.pick(conn_id.clone(), name.clone(), window, cx)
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

/// The `db ▾` pill on a connection row: this connection's focused database,
/// and a menu to switch it (or list every database) without leaving the row.
fn focus_switcher(
    ix: usize,
    conn_id: &str,
    focused: String,
    names: Vec<String>,
    explorer: WeakEntity<Explorer>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let conn_id = conn_id.to_owned();
    // The frame is drawn here: a ghost button paints no background of its
    // own, and the pill must stand out on a selected (grey) row too.
    div()
        .ml_1p5()
        .min_w_0()
        .flex_shrink(1.)
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        // The row's own click (select the connection) must not fire too.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            Button::new(("conn-focus", ix))
                .cursor_pointer()
                .xsmall()
                .ghost()
                .compact()
                .h(px(16.))
                .px_1p5()
                .rounded_full()
                .font_normal()
                .text_xs()
                .text_color(theme.muted_foreground)
                .label(focused.clone())
                .dropdown_caret(true)
                .tooltip("Focus another database of this connection")
                .dropdown_menu(move |mut menu, _, _| {
                    let focused_all = !names.contains(&focused);
                    let all = {
                        let (exp, cid) = (explorer.clone(), conn_id.clone());
                        // No icon: in a menu the left slot holds the check,
                        // which must stay on the left for every row.
                        PopupMenuItem::new("All databases")
                            .checked(focused_all)
                            .on_click(move |_, _, cx| {
                                let cid = cid.clone();
                                exp.update(cx, |e, cx| e.show_all_of(cid, cx)).ok();
                            })
                    };
                    menu = menu.item(all).separator().label("Databases");
                    for name in &names {
                        let (exp, cid, db) = (explorer.clone(), conn_id.clone(), name.clone());
                        menu = menu.item(
                            PopupMenuItem::new(name.clone())
                                .checked(*name == focused)
                                .on_click(move |_, window, cx| {
                                    let (cid, db) = (cid.clone(), db.clone());
                                    exp.update(cx, |e, cx| e.pick(cid, db, window, cx)).ok();
                                }),
                        );
                    }
                    menu
                }),
        )
}

fn render_connection_row(
    ix: usize,
    slot: &ExplorerSlot,
    selected: bool,
    is_active: bool,
    explorer: WeakEntity<Explorer>,
    cx: &App,
) -> ListItem {
    let theme = cx.theme();
    let conn_id = slot.id.clone();
    let connected = slot.is_connected();
    let connecting = slot.is_connecting();
    let env_color = environment_color(slot.config.environment, cx);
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
    let status_text: Option<(String, Hsla)> = match &slot.state {
        ExplorerSlotState::Disconnected => None,
        ExplorerSlotState::Connecting => Some(("…".into(), theme.muted_foreground)),
        ExplorerSlotState::Connected { .. } => match shown_count {
            Some(shown) if shown < db_count => {
                Some((format!("{shown}/{db_count}"), theme.muted_foreground))
            }
            _ if db_count > 1 => Some((format!("{db_count}"), theme.muted_foreground)),
            _ => None,
        },
        ExplorerSlotState::Failed(_) => Some(("!".into(), theme.danger)),
    };

    let focused_db = if connected {
        explorer
            .read_with(cx, |e, cx| e.focus_for(&conn_id, cx))
            .ok()
            .flatten()
    } else {
        None
    };

    let focus_names = slot.databases.read(cx).names().to_vec();
    let cid_focus = conn_id.clone();
    let exp_focus = explorer.clone();
    let cid_dbl = conn_id.clone();
    let exp_dbl = explorer.clone();
    let cid_disc = conn_id.clone();
    let exp_disc = explorer.clone();
    let cid_conn = conn_id.clone();
    let exp_conn = explorer.clone();
    let cid_console = conn_id;
    let exp_console = explorer;

    ListItem::new(ix)
        .group("explorer-row")
        .selected(selected && !is_active)
        .when(is_active, |this| {
            this.bg(env_color.unwrap_or(theme.primary).opacity(0.16))
        })
        .pl(px(10.))
        .cursor_pointer()
        .child(
            h_flex()
                .gap_1p5()
                .min_w_0()
                .text_sm()
                .when(!connected && !connecting, |this| {
                    this.text_color(theme.muted_foreground)
                })
                .when(is_active, |this| {
                    this.font_semibold().text_color(theme.foreground)
                })
                .when(connected && !is_active, |this| this.font_medium())
                // Connection state: green = connected, red = failed,
                // hollow grey = disconnected (a spinner replaces it while connecting).
                .child({
                    let failed = matches!(slot.state, ExplorerSlotState::Failed(_));
                    let dot = div().size_2().flex_shrink_0().rounded_full();
                    if connecting {
                        dot.bg(theme.primary.opacity(0.0)).into_any_element()
                    } else if connected {
                        // The fill fades in when the state flips (the key carries it).
                        crate::motion::dot_change(
                            SharedString::from(format!("dot-ok-{}-{dot_gen}", slot.id)),
                            dot.bg(theme.success),
                        )
                        .into_any_element()
                    } else if failed {
                        crate::motion::dot_change(
                            SharedString::from(format!("dot-fail-{}-{dot_gen}", slot.id)),
                            dot.bg(theme.danger),
                        )
                        .into_any_element()
                    } else {
                        dot.border_1()
                            .border_color(theme.muted_foreground)
                            .into_any_element()
                    }
                })
                .child(
                    crate::assets::config_icon(&slot.config)
                        .size_4()
                        .flex_shrink_0(),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child({
                            // Hover shows where it points (the full file path for SQLite).
                            let target: SharedString = slot.config.display_target().into();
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
                                .child(slot.config.display_name())
                        })
                        // Keep the focused database visible: the tree below
                        // starts at its schemas, so its name is nowhere else.
                        // A click switches this connection's database in place.
                        .when_some(focused_db, |this, db| {
                            this.child(focus_switcher(
                                ix,
                                &cid_focus,
                                db,
                                focus_names,
                                exp_focus,
                                cx,
                            ))
                        }),
                )
                .when(slot.config.read_only, |this| {
                    this.child(
                        div()
                            .px_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(theme.border)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("RO"),
                    )
                })
                .when(connecting, |this| {
                    this.child(Spinner::new().xsmall().color(theme.primary))
                })
                .when_some(status_text.filter(|_| !connecting), |this, (txt, color)| {
                    this.child(div().text_xs().text_color(color).child(txt))
                })
                .when(connected, |this| {
                    this.child(
                        h_flex()
                            .gap_0p5()
                            .invisible()
                            .group_hover("explorer-row", |s| s.visible())
                            .child(
                                Button::new(("conn-console", ix))
                                    .cursor_pointer()
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Plus)
                                    .tooltip("New Console on this connection")
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        let cid = cid_console.clone();
                                        exp_console
                                            .update(cx, |_, cx| {
                                                cx.emit(ExplorerEvent::NewConsole {
                                                    conn_id: cid,
                                                    database: None,
                                                })
                                            })
                                            .ok();
                                    }),
                            )
                            .child(
                                Button::new(("conn-disconnect", ix))
                                    .cursor_pointer()
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Unplug)
                                    .tooltip("Disconnect")
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        let cid = cid_disc.clone();
                                        exp_disc
                                            .update(cx, |_, cx| {
                                                cx.emit(ExplorerEvent::Disconnect(cid))
                                            })
                                            .ok();
                                    }),
                            ),
                    )
                })
                .when(!connected && !connecting, |this| {
                    this.child(
                        div()
                            .invisible()
                            .group_hover("explorer-row", |s| s.visible())
                            .child(
                                Button::new(("conn-connect", ix))
                                    .cursor_pointer()
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Plug)
                                    .tooltip("Connect")
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        let cid = cid_conn.clone();
                                        exp_conn
                                            .update(cx, |_, cx| {
                                                cx.emit(ExplorerEvent::Connect(cid))
                                            })
                                            .ok();
                                    }),
                            ),
                    )
                })
                // Last, so badges line up at the right edge on every row.
                .children(environment_tag(slot.config.environment, cx)),
        )
        .on_click(move |event, _, cx| {
            let cid = cid_dbl.clone();
            if event.click_count() == 2 && !connected && !connecting {
                exp_dbl
                    .update(cx, |_, cx| cx.emit(ExplorerEvent::Connect(cid)))
                    .ok();
            } else if connected {
                exp_dbl
                    .update(cx, |e, cx| {
                        e.active_conn = Some(cid.clone());
                        e.active_db = None;
                        e.active_table = None;
                        e.picker_dirty = true;
                        cx.emit(ExplorerEvent::SelectConnection(cid));
                        e.rebuild(cx);
                    })
                    .ok();
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{is_relation_id, node_id};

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
