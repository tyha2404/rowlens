//! The main window: toolbar (data source), explorer (left), console tabs
//! (center) and the status bar.
//!
//! One data source is active at a time. The explorer and every console get
//! their own session on it, so a long query or an open transaction in one
//! console never blocks the others.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{AppMenuBar, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, StyledExt as _, TitleBar, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_config::{
    ConsoleDrafts, ConsoleInfo, SavedConsole, SavedConsoles, SavedTool, TabOrder, move_tab,
    reusable_console,
};
use rowlens_core::{Connection, ConnectionConfig};

use crate::ai::{AiChat, AiChatEvent};
use crate::bookmarks::BookmarksPanel;
use crate::connection_manager::{ConnectionManager, ManagerEvent};
use crate::connections::{self, Connections, Source, environment_tag};
use crate::console::{ConsoleEvent, ConsoleTab, DbBinding};

/// How [`Workspace::open_console`] picks the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Reuse {
    /// Always a new tab.
    #[default]
    NewTab,
    /// A console of the same connection (and database, when one is given),
    /// the active one first; a new tab when none fits.
    SameTarget,
}

/// What to open in [`Workspace::open_console`].
#[derive(Default)]
pub(crate) struct OpenConsole {
    /// Saved connection id; `None`: the active connection.
    pub conn_id: Option<String>,
    /// `None`: the connection's default database.
    pub database: Option<String>,
    pub binding: DbBinding,
    /// `None`: the next free "Console N".
    pub title: Option<String>,
    pub sql: String,
    pub run: bool,
    pub reuse: Reuse,
}
use crate::dashboard::DashboardPanel;
use crate::databases::Databases;
use crate::diagram_view::DiagramPanel;
use crate::dump_view::{DumpPanel, DumpRequest};
use crate::explorer::{Explorer, ExplorerEvent};
use crate::history::{HistoryEvent, HistoryPanel, QueryHistory};
use crate::palette::{self, PaletteItem};
use crate::restore_view::{RestorePanel, RestoreRequest};
use crate::settings::{self, SettingsEvent, SettingsPanel, settings};
use crate::slots::{ConnectionSlot, ExplorerSlot, ExplorerSlotState, SourceState, slot_id};
use crate::tools::{ToolContext, ToolEvent, ToolTab};
use crate::{
    AddBookmark, AskAi, CancelQuery, CheckForUpdates, CloseConsole, CommitTransaction,
    ExplainAnalyze, ExplainQuery, FocusExplorerSearch, FormatSql, ImportConnections,
    MinimizeWindow, MoveTabLeft, MoveTabRight, NewConsole, OpenCommandPalette, OpenConnections,
    OpenDocs, OpenLogFile, OpenQuickOpen, OpenSettings, Quit, RenameSymbol, ReportIssue,
    RollbackTransaction, RunScript, RunStatement, ShowAbout, ShowHistory, ToggleAiPanel,
    ToggleFullScreen, ZoomWindow,
};
use gpui_kit::component::input::{Redo, Undo};

/// The window size is saved this long after the last resize.
const WINDOW_SAVE_DELAY: Duration = Duration::from_millis(1000);
/// A tab never grows wider than this: a long title or connection name is
/// shortened with an ellipsis (hover shows the whole text).
const TAB_MAX_WIDTH: f32 = 300.;

/// One tab of the strip: consoles, tables and tools share one order.
#[derive(Debug, Clone, PartialEq)]
enum TabKey {
    Console(EntityId),
    /// The key of a [`ToolTab`].
    Tool(String),
}

/// A tab being dragged to another place in the strip.
struct DraggedTab {
    tab: TabKey,
    /// Its place when the drag started.
    from: usize,
    title: SharedString,
}

/// The tab title that follows the pointer during a drag.
struct TabPreview(SharedString);

impl Render for TabPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .max_w(px(TAB_MAX_WIDTH))
            .truncate()
            .px_3()
            .py_1()
            .text_sm()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .shadow_md()
            .child(self.0.clone())
    }
}

/// Time between two steps of the strip while a dragged tab is held at its end.
const DRAG_SCROLL_EVERY: Duration = Duration::from_millis(16);

/// How far the strip from `left` to `right` scrolls on each step with a
/// dragged tab at `x`: faster closer to the end, nothing away from both.
fn edge_scroll(x: Pixels, left: Pixels, right: Pixels) -> Pixels {
    const EDGE: f32 = 40.;
    const FASTEST: f32 = 14.;
    let speed = |inside: Pixels| {
        let near = 1. - (f32::from(inside) / EDGE).clamp(0., 1.);
        (near * FASTEST).ceil()
    };
    px(speed(x - left) - speed(right - x))
}

/// Marks the edge of tab `ix` where the tab dragged from `from` will land.
fn drop_edge(style: StyleRefinement, from: usize, ix: usize, color: Hsla) -> StyleRefinement {
    match from.cmp(&ix) {
        std::cmp::Ordering::Greater => style.border_l_2().border_color(color),
        std::cmp::Ordering::Less => style.border_r_2().border_color(color),
        std::cmp::Ordering::Equal => style,
    }
}

/// `text` cut to `max` characters with a trailing ellipsis.
fn ellipsize(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{head}…")
}

/// Console text is saved this long after the last change.
const AUTOSAVE_DELAY: Duration = Duration::from_millis(800);

const WELCOME_SQL: &str = concat!(
    "-- Welcome to Rowlens.\n",
    "-- Pick a connection in the Database Explorer on the left,\n",
    "-- or add one with Connections.\n",
    "--\n",
    "-- ",
    crate::primary_label!("Enter"),
    ": run the statement at the cursor (or the selection)\n",
    "-- ",
    crate::primary_label!("Shift+Enter"),
    ": run the whole script\n",
    "-- ",
    crate::primary_label!("."),
    ": cancel the running statement\n",
    "-- ",
    crate::primary_label!("T"),
    " / ",
    crate::primary_label!("W"),
    ": new / close console\n",
    "-- Ctrl+Space or Alt+Space: completion\n",
    "-- ",
    crate::primary_label!("Alt+E"),
    ": query history\n\n",
    "SELECT 1 AS hello;\n",
);

/// The first console's note for a MongoDB (`json`) or Redis connection.
fn welcome_commands(json: bool) -> String {
    let example = if json {
        "{\"find\": \"users\", \"filter\": {}, \"limit\": 20}"
    } else {
        "VIEW mykey"
    };
    format!(
        "-- Statements here are {}.\n-- {}: run the statement at the cursor, {}: run the whole script.\n\n{example}\n",
        if json {
            "MongoDB command documents (JSON)"
        } else {
            "Redis commands (`VIEW <key>` reads a key of any type)"
        },
        crate::primary_label!("Enter"),
        crate::primary_label!("Shift+Enter"),
    )
}

pub struct Workspace {
    /// The user already agreed to quit with unsaved work.
    quit_confirmed: bool,
    connections: Entity<Connections>,
    manager: Entity<ConnectionManager>,
    explorer: Entity<Explorer>,
    empty_databases: Entity<Databases>,
    /// Open or connecting data sources, keyed by `slot_id`.
    slots: HashMap<String, ConnectionSlot>,
    /// Insertion order for ad-hoc slots (not in `connections`).
    adhoc_order: Vec<String>,
    /// Connection slot currently focused by the active tab / toolbar.
    active_conn: Option<String>,
    /// AI assistant docked on the right.
    ai: Entity<AiChat>,
    ai_open: bool,
    /// Scroll position of the tab strip, and the tab last scrolled into view.
    tab_scroll: ScrollHandle,
    tab_shown: std::cell::Cell<Option<usize>>,
    /// While a tab is dragged near an end of the strip: how far it scrolls on
    /// each step, and the task that does it.
    tab_drag_step: Pixels,
    tab_drag_scroll: Option<Task<()>>,
    history: Entity<QueryHistory>,
    history_panel: Entity<HistoryPanel>,
    settings_panel: Entity<SettingsPanel>,
    window_save: Option<Task<()>>,
    consoles: Vec<Entity<ConsoleTab>>,
    active: usize,
    /// Open tool tabs.
    tools: Vec<ToolTab>,
    /// The order of consoles and tools in the strip. `consoles` keeps the same
    /// order among themselves, since that is what is saved.
    tab_order: TabOrder<TabKey>,
    /// The open Bookmarks tab, refreshed when a bookmark is added.
    bookmarks_panel: Option<WeakEntity<BookmarksPanel>>,
    /// The tool tab shown instead of the active console.
    active_tool: Option<usize>,
    autosave: Option<Task<()>>,
    focus: FocusHandle,
    /// The in-window menu bar, where the platform has no native one (not macOS).
    menu_bar: Option<Entity<AppMenuBar>>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connections = cx.new(|_| Connections::load());
        let manager = cx.new(|cx| ConnectionManager::new(connections.clone(), window, cx));
        let empty_databases = cx.new(Databases::new);
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        let history = cx.new(QueryHistory::load);
        let history_panel = cx.new(|cx| HistoryPanel::new(history.clone(), window, cx));
        let settings_panel = cx.new(|cx| SettingsPanel::new(window, cx));
        let ai = cx.new(|cx| AiChat::new(window, cx));

        let subscriptions = vec![
            cx.subscribe_in(
                &settings_panel,
                window,
                |this, _, event: &SettingsEvent, window, cx| {
                    let SettingsEvent::Changed = event;
                    for console in this.consoles.clone() {
                        console.update(cx, |c, cx| c.apply_settings(window, cx));
                    }
                    cx.notify();
                },
            ),
            // "System" theme follows the desktop's light / dark switch.
            cx.observe_window_appearance(window, |_, window, cx| {
                settings::apply_appearance(window, cx);
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.schedule_window_save(window, cx);
            }),
            cx.subscribe_in(
                &explorer,
                window,
                |this, _, event: &ExplorerEvent, window, cx| match event {
                    ExplorerEvent::OpenTable {
                        conn_id,
                        database,
                        schema,
                        table,
                    } => this.open_table(conn_id, database.clone(), schema, table, window, cx),
                    ExplorerEvent::ShowTable {
                        conn_id,
                        database,
                        schema,
                        table,
                    } => this.show_open_table(conn_id, database.as_deref(), schema, table, cx),
                    ExplorerEvent::OpenPartition {
                        conn_id,
                        database,
                        schema,
                        table,
                        partition,
                    } => this.open_partition(
                        conn_id,
                        database.clone(),
                        schema,
                        table,
                        partition,
                        window,
                        cx,
                    ),
                    ExplorerEvent::Object { conn_id, action } => {
                        this.active_conn = Some(conn_id.clone());
                        crate::objects::handle(this, action.clone(), window, cx);
                    }
                    ExplorerEvent::Connect(conn_id) => {
                        this.connect_by_id(conn_id, window, cx);
                    }
                    ExplorerEvent::SelectConnection(conn_id) => {
                        this.active_conn = Some(conn_id.clone());
                        cx.notify();
                    }
                    ExplorerEvent::Disconnect(conn_id) => {
                        this.disconnect_slot(conn_id, window, cx);
                    }
                    ExplorerEvent::EditConnection(conn_id) => {
                        this.open_manager(Some(conn_id.clone()), None, window, cx);
                    }
                    ExplorerEvent::ToggleShowAll(conn_id) => {
                        this.toggle_show_all(conn_id, window, cx);
                    }
                    ExplorerEvent::ManageConnections => this.open_connections(window, cx),
                    ExplorerEvent::ImportConnections => this.open_import_connections(window, cx),
                    ExplorerEvent::ReloadConnections => {
                        this.connections.update(cx, |c, cx| c.reload(cx))
                    }
                    ExplorerEvent::ShowConnectionsFile => {
                        cx.reveal_path(&rowlens_config::config_dir().join("connections.toml"))
                    }
                    ExplorerEvent::NewConsole { conn_id, database } => {
                        // Opened on a database: locked to it.
                        let binding = if database.is_some() {
                            DbBinding::Pinned
                        } else {
                            DbBinding::Switchable
                        };
                        this.open_console(
                            OpenConsole {
                                conn_id: Some(conn_id.clone()),
                                database: database.clone(),
                                binding,
                                ..Default::default()
                            },
                            window,
                            cx,
                        );
                    }
                },
            ),
            cx.subscribe_in(
                &manager,
                window,
                |this, _, event: &ManagerEvent, window, cx| match event {
                    ManagerEvent::Connect(config) => {
                        window.close_dialog(cx);
                        this.connect_with(config.clone(), window, cx);
                    }
                    ManagerEvent::Adopted { adhoc, config } => {
                        this.adopt_slot(adhoc, config.clone(), cx);
                        this.tell_pending_safety(cx);
                    }
                    ManagerEvent::ImportRequested => {
                        window.close_dialog(cx);
                        this.open_import_connections(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &history_panel,
                window,
                |this, _, event: &HistoryEvent, window, cx| {
                    window.close_dialog(cx);
                    // Back on the connection it ran on (the active console
                    // when it fits); unknown connections use the active one.
                    let conn_id =
                        Some(event.connection_id.clone()).filter(|id| this.slots.contains_key(id));
                    this.open_console(
                        OpenConsole {
                            conn_id,
                            sql: event.sql.clone(),
                            run: event.run,
                            reuse: Reuse::SameTarget,
                            ..Default::default()
                        },
                        window,
                        cx,
                    );
                },
            ),
            cx.subscribe_in(
                &ai,
                window,
                |this, _, event: &AiChatEvent, window, cx| match event {
                    AiChatEvent::OpenSettings => this.open_ai_settings(window, cx),
                    AiChatEvent::Close => {
                        this.ai_open = false;
                        cx.notify();
                    }
                },
            ),
            cx.observe_in(&connections, window, |this, _, _, cx| {
                this.sync_explorer_slots(cx);
                this.tell_pending_safety(cx);
                cx.notify();
            }),
        ];

        let mut this = Self {
            quit_confirmed: false,
            connections,
            manager,
            explorer,
            empty_databases,
            slots: HashMap::new(),
            adhoc_order: Vec::new(),
            active_conn: None,
            ai,
            ai_open: false,
            menu_bar: (!cfg!(target_os = "macos")).then(|| AppMenuBar::new(cx)),
            tab_scroll: ScrollHandle::new(),
            tab_shown: std::cell::Cell::new(None),
            tab_drag_step: px(0.),
            tab_drag_scroll: None,
            history,
            history_panel,
            settings_panel,
            window_save: None,
            consoles: Vec::new(),
            active: 0,
            tools: Vec::new(),
            bookmarks_panel: None,
            active_tool: None,
            tab_order: TabOrder::default(),
            autosave: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |ws, cx| ws.confirm_quit(window, cx))
                .unwrap_or(true)
        });
        this._subscriptions.push(cx.on_app_quit(|this, cx| {
            // A pending autosave would be lost on quit: write now.
            this.autosave = None;
            let saved = this.saved_consoles(cx);
            if let Err(e) = saved.save(&SavedConsoles::default_path()) {
                tracing::warn!("cannot save consoles: {e}");
            }
            async {}
        }));

        // Restore the consoles of the previous session.
        let consoles_path = SavedConsoles::default_path();
        let loaded = SavedConsoles::try_load(&consoles_path);
        let had_saved_consoles = loaded.is_some();
        let saved = loaded.unwrap_or_default();
        this.restore_tabs(&saved, window, cx);
        if this.consoles.is_empty() && !had_saved_consoles {
            this.add_console(None, WELCOME_SQL, None, window, cx);
        }
        this.active_conn = this
            .active_console()
            .and_then(|c| c.read(cx).slot_id.clone());
        this.sync_explorer_slots(cx);
        this.sync_focus(cx);
        // Start with the workspace focused: its keybindings (Cmd/Ctrl+T) are
        // live, and a dialog closed later hands focus back here instead of
        // to the first toolbar button.
        this.focus.focus(window, cx);

        if let Some(e) = cx.try_global::<settings::SettingsLoadError>() {
            let message = format!("Settings could not be read, defaults are in use: {}", e.0);
            cx.defer_in(window, move |_, window, cx| {
                window.push_notification(Notification::error(message), cx);
            });
        }

        // Developer shortcut: connect straight to a URL without saving it.
        if let Ok(url) = std::env::var("ROWLENS_DATABASE_URL") {
            cx.defer_in(
                window,
                move |this, window, cx| match ConnectionConfig::from_url(&url) {
                    Ok(config) => {
                        // The same place is already saved: open that one, so
                        // the tree does not list it twice.
                        let saved = this
                            .connections
                            .read(cx)
                            .list()
                            .into_iter()
                            .find(|c| {
                                c.kind == config.kind
                                    && c.display_target() == config.display_target()
                                    && (!c.kind.is_networked() || c.remember_password)
                            })
                            .map(|c| c.id.clone());
                        match saved {
                            Some(id) => this.connect_by_id(&id, window, cx),
                            None => this.connect_with(config, window, cx),
                        }
                    }
                    Err(e) => {
                        window.push_notification(
                            Notification::error(format!("ROWLENS_DATABASE_URL: {e}")),
                            cx,
                        );
                    }
                },
            );
        }
        if let Some(updater) = cx
            .try_global::<crate::updater::AppUpdater>()
            .map(|g| g.0.clone())
        {
            this._subscriptions
                .push(cx.observe(&updater, |_, _, cx| cx.notify()));
            if settings::settings(cx).update.auto_check {
                updater.update(cx, |u, cx| u.check(false, cx));
            }
        }
        let weak = cx.entity().downgrade();
        cx.set_global(crate::updater::OpenTransactions(std::rc::Rc::new(
            move |id: Option<&str>, cx: &App| {
                weak.upgrade()
                    .map(|ws| {
                        ws.read(cx)
                            .consoles
                            .iter()
                            .map(|c| c.read(cx))
                            .filter(|c| id.is_none_or(|id| c.slot_id.as_deref() == Some(id)))
                            .filter(|c| c.in_transaction())
                            .map(|c| c.title.clone())
                            .collect()
                    })
                    .unwrap_or_default()
            },
        )));

        this
    }

    // ----- consoles -------------------------------------------------------

    /// Bring back the tabs of the previous session.
    fn restore_tabs(&mut self, saved: &SavedConsoles, window: &mut Window, cx: &mut Context<Self>) {
        for console in &saved.consoles {
            self.add_console(
                Some(console.title.clone()),
                &console.text,
                console.database.clone(),
                window,
                cx,
            );
            if let Some(table) = console.table.clone() {
                let as_console = settings(cx).query.open_tables_as_console;
                if let Some(active) = self.active_console() {
                    active.update(cx, |c, cx| match table.split_once('.') {
                        // Data views come back as data views (reloaded on connect).
                        Some((schema, name)) if !as_console => c.set_table_view(
                            schema,
                            name,
                            &console.filter,
                            &console.order,
                            window,
                            cx,
                        ),
                        _ => c.table = Some(table),
                    });
                }
            }
            let connection = console.connection.clone();
            let restored_slot_id = connection
                .as_deref()
                .and_then(|ident| self.saved_connection(ident, cx))
                .map(|c| (c.id, c.kind));
            let (restored_slot_id, restored_kind) = match restored_slot_id {
                Some((id, kind)) => (Some(id), Some(kind)),
                None => (None, None),
            };
            let binding = if console.pinned {
                DbBinding::Pinned
            } else {
                DbBinding::Switchable
            };
            if let Some(active) = self.active_console() {
                active.update(cx, |c, cx| {
                    c.connection = connection;
                    c.slot_id = restored_slot_id;
                    c.kind_hint = restored_kind;
                    c.set_binding(binding, cx);
                });
            }
        }
        self.active = saved.active.min(self.consoles.len().saturating_sub(1));
        for tool in &saved.tools {
            self.restore_tool(tool, cx);
        }
    }

    /// Put back the tab of a tool, empty until it is shown (see
    /// [`Self::fill_shown_tool`]). One whose connection was deleted is gone.
    fn restore_tool(&mut self, tool: &SavedTool, cx: &App) {
        let config = match &tool.connection {
            Some(ident) => match self.saved_connection(ident, cx) {
                Some(config) => Some(config),
                None => return,
            },
            None => None,
        };
        let conn_id = config.as_ref().map(slot_id);
        let key = tool_key(conn_id.as_deref(), &tool.key);
        let tab = TabKey::Tool(key.clone());
        if !can_reopen(&tool.kind) || self.tab_order.position(&tab).is_some() {
            return;
        }
        self.tab_order.push(tab.clone());
        self.tab_order.move_to(&tab, tool.place);
        self.tools.push(ToolTab {
            key,
            title: tool.title.clone().into(),
            conn_id,
            conn_badge: config.map(|c| (c.display_name().into(), c.environment)),
            view: None,
            saved: tool.clone(),
            dirty: false,
            _subscription: None,
        });
        if tool.shown {
            self.active_tool = Some(self.tools.len() - 1);
        }
    }

    /// The saved connection known as `ident`, also when it was opened from
    /// its URL then.
    fn saved_connection(&self, ident: &str, cx: &App) -> Option<ConnectionConfig> {
        self.connections
            .read(cx)
            .list()
            .into_iter()
            .find(|c| c.identity() == ident || adhoc_identity(c) == ident)
            .cloned()
    }

    /// The restored tool on screen can be built now.
    fn shown_tool_is_ready(&self) -> bool {
        let Some(tool) = self.active_tool.and_then(|ix| self.tools.get(ix)) else {
            return false;
        };
        tool.view.is_none()
            && tool
                .conn_id
                .as_ref()
                .is_none_or(|id| self.slots.get(id).is_some_and(|s| s.is_connected()))
    }

    /// Build the restored tool on screen, in its own tab.
    fn fill_shown_tool(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shown_tool_is_ready() {
            return;
        }
        let Some(tool) = self.active_tool.and_then(|ix| self.tools.get(ix)) else {
            return;
        };
        let (key, saved) = (tool.key.clone(), tool.saved.clone());
        if let Some(id) = tool.conn_id.clone() {
            self.active_conn = Some(id);
        }
        self.reopen_tool(saved, window, cx);
        // The tool could not be opened (or opened as another tab): an empty
        // tab must not stay behind.
        if let Some(ix) = self
            .tools
            .iter()
            .position(|t| t.key == key && t.view.is_none())
        {
            self.remove_tool(ix, window, cx);
        }
    }

    /// Open the tool `saved` describes, on the active connection.
    /// [`can_reopen`] lists the kinds.
    fn reopen_tool(&mut self, saved: SavedTool, window: &mut Window, cx: &mut Context<Self>) {
        let SavedTool {
            kind,
            database,
            schema,
            object,
            object_kind,
            object_extra,
            tables,
            sql,
            ..
        } = saved;
        match kind.as_str() {
            "bookmarks" => self.open_bookmarks(window, cx),
            "sql-diff" => self.open_sql_diff(window, cx),
            "er-diagram" => self.open_diagram_for(database, window, cx),
            "dashboard" => self.open_dashboard_for(database, window, cx),
            "import" => self.open_import(window, cx),
            "data-transfer" => self.open_data_transfer(window, cx),
            "schema-compare" => self.open_schema_compare(window, cx),
            "data-compare" => self.open_data_compare(window, cx),
            "query-builder" => crate::query_builder_view::open_query_builder(self, window, cx),
            "restore" => self.open_restore(RestoreRequest { database }, window, cx),
            "dump" => {
                let request = DumpRequest {
                    database,
                    schema,
                    tables,
                };
                self.open_dump(request, window, cx);
            }
            "export" => {
                self.open_export(sql.unwrap_or_default(), database, object, window, cx);
            }
            "designer" => {
                let schema = schema.unwrap_or_default();
                crate::table_designer::open_designer(self, database, schema, object, window, cx);
            }
            "ddl" => {
                let kind = object_kind
                    .as_deref()
                    .and_then(crate::objects::ObjectKind::from_key);
                if let (Some(kind), Some(name)) = (kind, object) {
                    let target = crate::objects::ObjectRef {
                        database,
                        schema: schema.unwrap_or_default(),
                        kind,
                        name,
                        extra: object_extra,
                    };
                    crate::ddl_viewer::open_object_ddl(self, target, window, cx);
                }
            }
            _ => {}
        }
    }

    /// What a restored tool shows before its connection is open.
    fn render_waiting_tool(&self, tool: &ToolTab, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let slot = tool.conn_id.as_ref().and_then(|id| self.slots.get(id));
        let name = tool.conn_badge.as_ref().map(|(name, _)| name.clone());
        let name = name.unwrap_or_default();
        // The text, the button that connects, and whether it is under way.
        let (text, button, busy): (String, Option<&'static str>, bool) = match slot {
            None if tool.conn_id.is_some() => {
                let text = format!("The connection {name} was deleted. Close this tab.");
                (text, None, false)
            }
            None => ("Opening…".into(), None, true),
            Some(slot) => match &slot.state {
                SourceState::Disconnected => {
                    let text = format!("Connect to {name} to open this tab again.");
                    (text, Some("Connect"), false)
                }
                SourceState::Connecting(_) => (format!("Connecting to {name}…"), None, true),
                SourceState::Failed(error) => (error.clone(), Some("Retry"), false),
                SourceState::Connected { .. } => ("Opening…".into(), None, true),
            },
        };
        let conn_id = tool.conn_id.clone();
        v_flex()
            .id("tool-waiting")
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .when(busy, |this| {
                this.child(Spinner::new().small().color(theme.primary))
            })
            .child(
                div()
                    .max_w(px(480.))
                    .min_w_0()
                    .text_center()
                    .whitespace_normal()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(text),
            )
            .when_some(button.zip(conn_id), |this, (label, id)| {
                this.child(
                    Button::new("tool-connect")
                        .cursor_pointer()
                        .small()
                        .primary()
                        .label(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.connect_by_id(&id, window, cx)
                        })),
                )
            })
            .test_support()
            .into_any_element()
    }

    pub(crate) fn add_console(
        &mut self,
        title: Option<String>,
        text: &str,
        database: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The lowest free number, so table and tool tabs do not leave gaps.
        let title = title.unwrap_or_else(|| {
            let n = (1..)
                .find(|n| {
                    let name = format!("Console {n}");
                    !self
                        .consoles
                        .iter()
                        .any(|c| c.read(cx).title.as_ref() == name)
                })
                .unwrap_or(1);
            format!("Console {n}")
        });
        let active_conn = self.active_conn.clone();
        let (databases, active_source, history) = (
            self.active_databases(),
            self.active_source().cloned(),
            self.history.clone(),
        );
        let console =
            cx.new(|cx| ConsoleTab::new(title, text, database, databases, history, window, cx));
        if let Some(source) = active_source {
            let ident = source.identity();
            console.update(cx, |c, cx| {
                c.slot_id = active_conn;
                c.connection = Some(ident);
                c.set_source(Some(source), cx);
            });
        } else if let Some(slot_id) = active_conn {
            let kind = self.slots.get(&slot_id).map(|s| s.config.kind);
            console.update(cx, |c, _| {
                c.slot_id = Some(slot_id);
                c.kind_hint = kind;
            });
        }
        // Detached: they end with the console, not with the workspace.
        cx.subscribe_in(
            &console,
            window,
            |this, console, event: &ConsoleEvent, window, cx| match event {
                ConsoleEvent::TextChanged => this.schedule_autosave(cx),
                ConsoleEvent::DatabaseChanged => {
                    if this
                        .active_console()
                        .is_some_and(|active| console == active)
                    {
                        this.sync_focus(cx);
                    }
                }
                ConsoleEvent::OpenQuery {
                    title,
                    sql,
                    database,
                    binding,
                } => {
                    let conn_id = console.read(cx).slot_id.clone();
                    this.open_console(
                        OpenConsole {
                            conn_id,
                            database: database.clone(),
                            binding: *binding,
                            title: Some(title.clone()),
                            sql: sql.clone(),
                            run: true,
                            ..Default::default()
                        },
                        window,
                        cx,
                    );
                }
                ConsoleEvent::OpenInConsole {
                    sql,
                    database,
                    binding,
                } => {
                    let conn_id = console.read(cx).slot_id.clone();
                    this.open_console(
                        OpenConsole {
                            conn_id,
                            database: database.clone(),
                            binding: *binding,
                            sql: sql.clone(),
                            ..Default::default()
                        },
                        window,
                        cx,
                    );
                }
                ConsoleEvent::ExportAll {
                    sql,
                    table,
                    database,
                } => this.open_export(sql.clone(), database.clone(), table.clone(), window, cx),
            },
        )
        .detach();
        cx.observe(&console, |_, _, cx| cx.notify()).detach();
        self.tab_order.push(TabKey::Console(console.entity_id()));
        self.consoles.push(console);
        // A new console is shown, even when a tool tab was active.
        self.active_tool = None;
        self.active = self.consoles.len() - 1;
        self.schedule_autosave(cx);
        self.sync_focus(cx);
        cx.notify();
    }

    /// Ctrl+T: a console on the database the active console works in.
    fn new_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let database = self
            .active_conn
            .as_deref()
            .and_then(|id| self.explorer.read(cx).working_db(id));
        self.open_console(
            OpenConsole {
                database,
                ..Default::default()
            },
            window,
            cx,
        );
    }

    /// The one way to open (or reuse) a console. See [`OpenConsole`].
    pub(crate) fn open_console(
        &mut self,
        spec: OpenConsole,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ConsoleTab>> {
        if let Some(id) = spec.conn_id.filter(|id| self.slots.contains_key(id)) {
            self.active_conn = Some(id);
        }
        let reused = match spec.reuse {
            Reuse::NewTab => None,
            Reuse::SameTarget => self.reusable_console(spec.database.as_deref(), cx),
        };
        let console = match reused {
            Some(ix) => {
                self.activate(ix, cx);
                self.consoles[ix].clone()
            }
            None => {
                let text = if spec.sql.is_empty() {
                    self.take_draft(spec.database.as_deref(), cx)
                } else {
                    String::new()
                };
                self.add_console(spec.title, &text, spec.database, window, cx);
                self.active_console()?.clone()
            }
        };
        let (sql, run, binding) = (spec.sql, spec.run, spec.binding);
        console.update(cx, |c, cx| {
            if reused.is_none() {
                c.set_binding(binding, cx);
            }
            if !sql.is_empty() {
                c.insert_statement(&sql, window, cx);
                if run {
                    c.run_sql(sql, window, cx);
                }
            }
            c.focus_editor(window, cx);
        });
        self.schedule_autosave(cx);
        self.sync_focus(cx);
        cx.notify();
        Some(console)
    }

    /// A console of the active connection working in `database` (any of its
    /// databases when `None`) to reuse, the active console first.
    fn reusable_console(&self, database: Option<&str>, cx: &App) -> Option<usize> {
        let slot_id = self.active_conn.as_deref()?;
        let infos: Vec<(Option<String>, Option<String>, bool)> = self
            .consoles
            .iter()
            .map(|c| {
                let c = c.read(cx);
                (
                    c.slot_id.clone(),
                    c.effective_database(cx),
                    c.is_table_view(),
                )
            })
            .collect();
        let infos: Vec<ConsoleInfo<'_>> = infos
            .iter()
            .map(|(slot, db, table_view)| ConsoleInfo {
                slot_id: slot.as_deref(),
                database: db.as_deref(),
                table_view: *table_view,
            })
            .collect();
        let active = (self.active_tool.is_none() && !self.consoles.is_empty())
            .then_some(self.active.min(self.consoles.len().saturating_sub(1)));
        reusable_console(&infos, active, slot_id, database)
    }

    pub(crate) fn active_console(&self) -> Option<&Entity<ConsoleTab>> {
        if self.consoles.is_empty() {
            None
        } else {
            Some(&self.consoles[self.active.min(self.consoles.len() - 1)])
        }
    }

    /// The console on screen: `None` while a tool tab covers it.
    fn shown_console(&self) -> Option<&Entity<ConsoleTab>> {
        match self.active_tool {
            Some(_) => None,
            None => self.active_console(),
        }
    }

    /// `(title, text)` of every open console, in tab order.
    pub(crate) fn console_sources(&self, cx: &App) -> Vec<(String, String)> {
        self.consoles
            .iter()
            .map(|c| {
                let c = c.read(cx);
                (c.title.to_string(), c.text(cx))
            })
            .collect()
    }

    fn activate_tool(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tools.len() {
            return;
        }
        self.active_tool = Some(ix);
        self.schedule_autosave(cx);
        if let Some(cid) = self.tools.get(ix).and_then(|t| t.conn_id.clone()) {
            self.active_conn = Some(cid.clone());
            self.explorer
                .update(cx, |e, cx| e.follow_console(Some(cid), None, None, cx));
        }
        cx.notify();
    }

    fn activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.active_tool = None;
        if self.consoles.is_empty() {
            self.active = 0;
        } else {
            self.active = ix.min(self.consoles.len() - 1);
            if let Some(slot_id) = self
                .active_console()
                .and_then(|c| c.read(cx).slot_id.clone())
            {
                self.active_conn = Some(slot_id);
            }
        }
        self.schedule_autosave(cx);
        self.sync_focus(cx);
        cx.notify();
    }

    /// The tab on screen.
    fn shown_tab(&self) -> Option<TabKey> {
        match self.active_tool {
            Some(ix) => self.tools.get(ix).map(|t| TabKey::Tool(t.key.clone())),
            None => self
                .active_console()
                .map(|c| TabKey::Console(c.entity_id())),
        }
    }

    fn console_ix(&self, id: EntityId) -> Option<usize> {
        self.consoles.iter().position(|c| c.entity_id() == id)
    }

    fn show_tab(&mut self, tab: &TabKey, cx: &mut Context<Self>) {
        match tab {
            TabKey::Console(id) => {
                if let Some(ix) = self.console_ix(*id) {
                    self.activate(ix, cx);
                }
            }
            TabKey::Tool(key) => {
                if let Some(ix) = self.tools.iter().position(|t| t.key == *key) {
                    self.activate_tool(ix, cx);
                }
            }
        }
    }

    /// Put a tab at position `to` of the strip. The shown tab stays shown,
    /// and the order is saved.
    fn move_tab_to(&mut self, tab: &TabKey, to: usize, cx: &mut Context<Self>) {
        if !self.tab_order.move_to(tab, to) {
            return; // closed during the drag
        }
        if let TabKey::Console(id) = tab
            && let Some(from) = self.console_ix(*id)
        {
            let to = self
                .tab_order
                .iter()
                .take_while(|t| *t != tab)
                .filter(|t| matches!(t, TabKey::Console(_)))
                .count();
            self.active = move_tab(&mut self.consoles, self.active, from, to);
        }
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// A tab is dragged over the window: near an end of the strip, keep
    /// scrolling that way for as long as it is held there.
    fn drag_tab_moved(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let strip = self.tab_scroll.bounds();
        self.tab_drag_step = if (strip.top()..=strip.bottom()).contains(&at.y) {
            edge_scroll(at.x, strip.left(), strip.right())
        } else {
            px(0.)
        };
        if self.tab_drag_step == px(0.) {
            self.tab_drag_scroll = None;
        } else if self.tab_drag_scroll.is_none() {
            self.tab_drag_scroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(DRAG_SCROLL_EVERY).await;
                    if !matches!(
                        this.update(cx, |ws, cx| ws.scroll_dragged_tab(cx)),
                        Ok(true)
                    ) {
                        return;
                    }
                }
            }));
        }
    }

    /// One step of the scrolling; `false` when it is over.
    fn scroll_dragged_tab(&mut self, cx: &mut Context<Self>) -> bool {
        let mut offset = self.tab_scroll.offset();
        let x = (offset.x + self.tab_drag_step)
            .min(px(0.))
            .max(-self.tab_scroll.max_offset().x);
        if !cx.has_active_drag() || x == offset.x {
            self.tab_drag_scroll = None;
            return false;
        }
        offset.x = x;
        self.tab_scroll.set_offset(offset);
        cx.notify();
        true
    }

    /// Move the shown tab one place left or right.
    fn move_active_tab(&mut self, right: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.shown_tab() else {
            return;
        };
        if let Some(ix) = self.tab_order.position(&tab) {
            let to = if right { ix + 1 } else { ix.saturating_sub(1) };
            self.move_tab_to(&tab, to, cx);
        }
    }

    /// The explorer and the assistant follow the active console's connection, database and table.
    fn sync_focus(&mut self, cx: &mut Context<Self>) {
        let (slot_id, database, effective_db, table) = match self.active_console() {
            Some(console) => {
                let c = console.read(cx);
                (
                    c.slot_id.clone(),
                    c.database(),
                    c.effective_database(cx),
                    c.table.clone(),
                )
            }
            None => (None, None, None, None),
        };
        if let Some(id) = &slot_id {
            self.active_conn = Some(id.clone());
        }
        self.explorer.update(cx, |e, cx| {
            e.follow_console(self.active_conn.clone(), effective_db, table, cx)
        });
        let ctx = self.tool_context();
        let console = self.active_console().cloned();
        self.ai
            .update(cx, |a, cx| a.set_target(ctx, database, console, cx));
    }

    /// What would be lost by quitting now, as a sentence (`None`: nothing).
    fn unsaved_work(&self, cx: &App) -> Option<String> {
        let mut parts = Vec::new();
        let edits: usize = self
            .consoles
            .iter()
            .map(|c| c.read(cx).pending_edits(cx))
            .sum();
        if edits > 0 {
            parts.push(format!(
                "{} in result grids",
                crate::results::plural(edits, "unsaved change")
            ));
        }
        let txs = self
            .consoles
            .iter()
            .filter(|c| c.read(cx).in_transaction())
            .count();
        if txs > 0 {
            parts.push(crate::results::plural(txs, "open transaction"));
        }
        let tools = self.tools.iter().filter(|t| t.dirty).count();
        if tools > 0 {
            parts.push(format!(
                "{} with unapplied changes",
                crate::results::plural(tools, "tab")
            ));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// Whether the app may quit now; otherwise ask first and quit when the
    /// user agrees.
    fn confirm_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.quit_confirmed {
            return true;
        }
        let Some(lost) = self.unsaved_work(cx) else {
            return true;
        };
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .ok_variant(ButtonVariant::Danger)
                .title("Quit with unsaved work?")
                .description(format!(
                    "There are {lost}. Quitting discards the changes and rolls open \
                     transactions back."
                ))
                .show_cancel(true)
                .ok_text("Discard and quit")
                .on_ok(move |_, _, cx| {
                    this.update(cx, |ws, _| ws.quit_confirmed = true).ok();
                    cx.quit();
                    true
                })
        });
        false
    }

    /// Close a console, confirming first if it holds an open transaction
    /// or unsaved grid edits.
    fn close_console(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(console) = self.consoles.get(ix).cloned() else {
            return;
        };
        let (in_tx, pending, title) = {
            let c = console.read(cx);
            (c.in_transaction(), c.pending_edits(cx), c.title.clone())
        };
        let (heading, description, ok_text) = match (in_tx, pending) {
            (false, 0) => return self.remove_console(&console, window, cx),
            (true, 0) => (
                "Uncommitted transaction",
                format!("“{title}” has an open transaction. Closing it rolls the changes back."),
                "Roll back and close",
            ),
            (false, n) => (
                "Discard unsaved changes?",
                format!(
                    "“{title}” has {} (not submitted). Closing it discards {}.",
                    crate::results::plural(n, "unsaved change"),
                    if n == 1 { "it" } else { "them" }
                ),
                "Discard and close",
            ),
            (true, n) => (
                "Discard unsaved work?",
                format!(
                    "“{title}” has an open transaction and {}. \
                     Closing it rolls the transaction back and discards the changes.",
                    crate::results::plural(n, "unsaved change")
                ),
                "Discard and close",
            ),
        };
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            let console = console.clone();
            alert
                .ok_variant(ButtonVariant::Danger)
                .title(heading)
                .description(description.clone())
                .show_cancel(true)
                .ok_text(ok_text)
                .on_ok(move |_, window, cx| {
                    let console = console.clone();
                    this.update(cx, |ws, cx| ws.remove_console(&console, window, cx))
                        .ok();
                    true
                })
        });
    }

    /// Identity of the connection a console belongs to.
    fn connection_identity(&self, slot_id: Option<&str>) -> Option<String> {
        slot_id
            .and_then(|id| self.slots.get(id))
            .map(|slot| slot.config().identity())
    }

    /// Remember the SQL of a console being closed, under its exact
    /// connection and database (the one it works in, default resolved), so
    /// only a console of that same place shows it again.
    fn keep_draft(&self, console: &Entity<ConsoleTab>, cx: &App) {
        let c = console.read(cx);
        if c.is_table_view() || c.table.is_some() {
            return;
        }
        let Some(connection) = self
            .connection_identity(c.slot_id.as_deref())
            .or_else(|| c.connection.clone())
        else {
            return;
        };
        let text = c.text(cx);
        if text.trim() == WELCOME_SQL.trim() {
            return;
        }
        let database = c.effective_database(cx);
        cx.background_spawn(async move {
            let path = ConsoleDrafts::default_path();
            let mut drafts = ConsoleDrafts::load(&path);
            drafts.put(&connection, database.as_deref(), &text);
            if let Err(e) = drafts.save(&path) {
                tracing::warn!("cannot save console draft: {e}");
            }
        })
        .detach();
    }

    /// The draft left by a closed console of the active connection and
    /// `database` (its default when `None`), taken from disk.
    fn take_draft(&self, database: Option<&str>, cx: &App) -> String {
        let Some(ident) = self.connection_identity(self.active_conn.as_deref()) else {
            return String::new();
        };
        let default = self
            .active_databases()
            .read(cx)
            .default_name()
            .map(str::to_owned);
        let database = database.map(str::to_owned).or(default);
        let path = ConsoleDrafts::default_path();
        let mut drafts = ConsoleDrafts::load(&path);
        let Some(text) = drafts.take(&ident, database.as_deref()) else {
            return String::new();
        };
        if let Err(e) = drafts.save(&path) {
            tracing::warn!("cannot update console drafts: {e}");
        }
        text
    }

    fn remove_console(
        &mut self,
        console: &Entity<ConsoleTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.consoles.iter().position(|c| c == console) else {
            return;
        };
        let tab = TabKey::Console(console.entity_id());
        let was_shown = self.shown_tab().as_ref() == Some(&tab);
        self.keep_draft(console, cx);
        console.update(cx, |c, cx| c.set_source(None, cx)); // closes its session
        self.consoles.remove(ix);
        if self.active >= ix && self.active > 0 {
            self.active -= 1;
        }
        let next = self.tab_order.remove(&tab);
        self.schedule_autosave(cx);
        // The assistant lets go of the closed console.
        self.sync_focus(cx);
        if was_shown {
            self.show_after_close(next, window, cx);
        } else if let Some(ix) = self.active_tool {
            // The explorer stays on the shown tool's connection.
            self.activate_tool(ix, cx);
        }
        cx.notify();
    }

    /// Show the tab next to the one just closed. The focus was inside the
    /// closed tab: it goes to the workspace, so the shortcuts keep working.
    fn show_after_close(
        &mut self,
        next: Option<TabKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = next {
            self.show_tab(&tab, cx);
        }
        self.focus.focus(window, cx);
    }

    // ----- tools ----------------------------------------------------------

    /// What a tool needs to reach the active connected server.
    pub fn tool_context(&self) -> Option<ToolContext> {
        let slot = self.active_slot()?;
        let source = slot.source()?.clone();
        Some(ToolContext {
            source,
            databases: slot.databases.clone(),
        })
    }

    /// Show the tab of `tool` for the active connection, creating it with
    /// `create` if it is not open.
    pub fn open_tool<V: Render + EventEmitter<ToolEvent>>(
        &mut self,
        tool: SavedTool,
        window: &mut Window,
        cx: &mut Context<Self>,
        create: impl FnOnce(&mut Window, &mut Context<Self>) -> Entity<V>,
    ) {
        self.open_tool_in(tool, false, window, cx, create);
    }

    /// Show a tool tab that does not belong to any connection (one per app).
    pub fn open_global_tool<V: Render + EventEmitter<ToolEvent>>(
        &mut self,
        tool: SavedTool,
        window: &mut Window,
        cx: &mut Context<Self>,
        create: impl FnOnce(&mut Window, &mut Context<Self>) -> Entity<V>,
    ) {
        self.open_tool_in(tool, true, window, cx, create);
    }

    fn open_tool_in<V: Render + EventEmitter<ToolEvent>>(
        &mut self,
        saved: SavedTool,
        global: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        create: impl FnOnce(&mut Window, &mut Context<Self>) -> Entity<V>,
    ) {
        let title = SharedString::from(saved.title.clone());
        let (key, conn_id, conn_badge) = if global {
            (saved.key.clone(), None, None)
        } else {
            let conn_id = self.active_conn.clone();
            let scoped_key = tool_key(conn_id.as_deref(), &saved.key);
            let badge = self.active_slot().map(|slot| {
                let cfg = slot.config();
                (SharedString::from(cfg.display_name()), cfg.environment)
            });
            (scoped_key, conn_id, badge)
        };
        let existing = self.tools.iter().position(|t| t.key == key);
        if let Some(ix) = existing
            && self.tools[ix].view.is_some()
        {
            self.active_tool = Some(ix);
            self.schedule_autosave(cx);
            cx.notify();
            return;
        }
        let view = create(window, cx);
        let event_key = key.clone();
        let tool_conn = conn_id.clone();
        let subscription = cx.subscribe_in(
            &view,
            window,
            move |this, _, event: &ToolEvent, window, cx| match event {
                ToolEvent::OpenInConsole {
                    title,
                    sql,
                    run,
                    target: None,
                } => {
                    this.sql_to_console(title.clone(), sql.clone(), *run, window, cx);
                }
                ToolEvent::OpenInConsole {
                    title,
                    sql,
                    run,
                    target: Some(target),
                } => {
                    // SQL of a tool belongs to its connection and database:
                    // never into a console of another one.
                    let conn_id = target.conn_id.clone().or_else(|| tool_conn.clone());
                    if let Some(id) = &conn_id
                        && !this.slots.contains_key(id)
                    {
                        window.push_notification(
                            Notification::warning(
                                "That connection is not open. Connect to it first.",
                            ),
                            cx,
                        );
                        return;
                    }
                    let database = target.database.clone().or_else(|| {
                        let slot = this.slots.get(conn_id.as_deref()?)?;
                        slot.databases.read(cx).default_name().map(str::to_owned)
                    });
                    this.open_console(
                        OpenConsole {
                            conn_id,
                            database,
                            binding: DbBinding::Pinned,
                            reuse: if title.is_some() {
                                Reuse::NewTab
                            } else {
                                Reuse::SameTarget
                            },
                            title: title.clone(),
                            sql: sql.clone(),
                            run: *run,
                        },
                        window,
                        cx,
                    );
                }
                ToolEvent::TitleChanged(title) => {
                    if let Some(tab) = this.tools.iter_mut().find(|t| t.key == event_key) {
                        tab.title = title.clone();
                        cx.notify();
                    }
                }
                ToolEvent::DirtyChanged(dirty) => {
                    if let Some(tab) = this.tools.iter_mut().find(|t| t.key == event_key) {
                        tab.dirty = *dirty;
                        cx.notify();
                    }
                }
            },
        );
        self.tab_order.push(TabKey::Tool(key.clone()));
        let tab = ToolTab {
            key,
            title,
            conn_id,
            conn_badge,
            view: Some(view.into()),
            saved,
            dirty: false,
            _subscription: Some(subscription),
        };
        self.active_tool = Some(match existing {
            // A restored tab is filled where it is.
            Some(ix) => {
                self.tools[ix] = tab;
                ix
            }
            None => {
                self.tools.push(tab);
                self.tools.len() - 1
            }
        });
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// Close a tool tab, confirming first if it holds unsaved edits.
    fn close_tool(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tools.get(ix) else {
            return;
        };
        if !tab.dirty {
            return self.remove_tool(ix, window, cx);
        }
        let key = tab.key.clone();
        let title = tab.title.clone();
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            let key = key.clone();
            alert
                .ok_variant(ButtonVariant::Danger)
                .title("Discard unsaved changes?")
                .description(format!(
                    "“{title}” has changes that were not applied. Closing it discards them."
                ))
                .show_cancel(true)
                .ok_text("Discard and close")
                .on_ok(move |_, window, cx| {
                    let key = key.clone();
                    this.update(cx, |ws, cx| {
                        if let Some(ix) = ws.tools.iter().position(|t| t.key == key) {
                            ws.remove_tool(ix, window, cx);
                        }
                    })
                    .ok();
                    true
                })
        });
    }

    fn remove_tool(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tools.len() {
            return;
        }
        let tab = TabKey::Tool(self.tools.remove(ix).key);
        self.schedule_autosave(cx);
        let next = self.tab_order.remove(&tab);
        match self.active_tool {
            Some(a) if a == ix => {
                self.active_tool = None;
                self.show_after_close(next, window, cx);
            }
            Some(a) if a > ix => self.active_tool = Some(a - 1),
            _ => {}
        }
        cx.notify();
    }

    /// The tool context, or a notification asking to connect first.
    fn require_tool_context(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ToolContext> {
        let ctx = self.tool_context();
        if ctx.is_none() {
            window.push_notification(Notification::warning("Connect to a database first."), cx);
        }
        ctx
    }

    /// AI assistant, seeded with the console's current statement.
    pub fn open_bookmarks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut created = None;
        self.open_global_tool(
            SavedTool::new("bookmarks", "bookmarks", "Saved queries"),
            window,
            cx,
            |window, cx| {
                let panel = cx.new(|cx| BookmarksPanel::new(window, cx));
                created = Some(panel.downgrade());
                panel
            },
        );
        if created.is_some() {
            self.bookmarks_panel = created;
        }
    }

    /// Ctrl+D: save the console's selection, or its whole script.
    pub fn add_bookmark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(console) = self.active_console().cloned() else {
            window.push_notification(
                Notification::warning("Nothing to save: the console is empty."),
                cx,
            );
            return;
        };
        console.update(cx, |c, cx| c.dismiss_overlays(cx));
        let Some(sql) = console.read(cx).script_to_save(cx) else {
            window.push_notification(
                Notification::warning("Nothing to save: the console is empty."),
                cx,
            );
            return;
        };
        let connection_id = console.read(cx).slot_id.clone();
        let connection_name = connection_id
            .as_deref()
            .and_then(|id| self.slots.get(id))
            .map(|slot| slot.config().display_name());
        let database = console.read(cx).effective_database(cx);
        let suggested: String = sql
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(40)
            .collect();
        let field = |value: String,
                     placeholder: &'static str,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let name = field(suggested, "name", window, cx);
        let folder = field(String::new(), "folder (optional)", window, cx);
        let tags = field(String::new(), "tags, comma separated", window, cx);
        let ws = cx.entity().downgrade();
        let (n, f, t) = (name.clone(), folder.clone(), tags.clone());
        let save = move |window: &mut Window, cx: &mut App| {
            let name = n.read(cx).value().trim().to_string();
            if name.is_empty() {
                return;
            }
            let folder = Some(f.read(cx).value().trim().to_string()).filter(|s| !s.is_empty());
            let bookmark = rowlens_config::QueryBookmark {
                id: rowlens_config::new_id(),
                name,
                folder,
                tags: crate::bookmarks::parse_tags(&t.read(cx).value()),
                sql: sql.clone(),
                connection_id: connection_id.clone(),
                connection_name: connection_name.clone(),
                database: database.clone(),
            };
            window.close_dialog(cx);
            let note = match crate::bookmarks::add(bookmark) {
                Ok(()) => Notification::success("Query saved"),
                Err(e) => Notification::error(format!("Cannot save the query: {e}")),
            };
            window.push_notification(note, cx);
            ws.update(cx, |ws, cx| {
                if let Some(panel) = ws.bookmarks_panel.as_ref().and_then(|p| p.upgrade()) {
                    panel.update(cx, |p, cx| p.reload(cx));
                }
            })
            .ok();
        };
        let focus = name.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let save = save.clone();
            dialog
                .title("Save query")
                .w(px(420.))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Input::new(&name).small())
                        .child(Input::new(&folder).small())
                        .child(Input::new(&tags).small()),
                )
                .footer(
                    h_flex().w_full().justify_end().child(
                        Button::new("bookmark-save")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::SAVE)
                            .label("Save")
                            .on_click(move |_, window, cx| save(window, cx)),
                    ),
                )
        });
        window.defer(cx, move |window, cx| {
            focus.update(cx, |i, cx| i.focus(window, cx))
        });
    }

    /// Ctrl+I: show the assistant, seeded with the console's current
    /// statement (or focus its input).
    pub fn open_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self
            .active_console()
            .and_then(|c| c.read(cx).current_statement(cx))
            .unwrap_or_default();
        // The shortcut toggles the panel when there is nothing to ask about.
        // and when the box already holds this statement (pressed again).
        let asked = self.ai.read(cx).input_text(cx);
        if self.ai_open && (text.trim().is_empty() || asked.trim() == text.trim()) {
            self.ai_open = false;
            cx.notify();
            return;
        }
        self.ai_open = true;
        self.sync_focus(cx);
        self.ai.update(cx, |a, cx| a.seed(text, window, cx));
        cx.notify();
    }

    /// Show or hide the AI panel (the toolbar button and the View menu).
    fn toggle_ai_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ai_open {
            self.ai_open = false;
            // The panel's input may hold the focus: take it back, or the
            // workspace shortcuts stop working until the next click.
            self.focus.focus(window, cx);
            cx.notify();
        } else {
            self.open_ai(window, cx);
        }
    }

    /// The connection manager, on the active connection.
    fn open_connections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.active_conn.clone();
        self.open_manager(id, None, window, cx);
    }

    /// File ▸ Import Connections…: search this computer for the connections
    /// other tools saved, by kind of database.
    fn open_import_connections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connections = self.connections.clone();
        let view = cx.new(|cx| crate::import_view::ImportView::new(connections, window, cx));
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Import connections")
                .w(px(640.))
                .child(view.clone())
        });
    }

    fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.open_alert_dialog(cx, |alert, _, _| {
            alert
                .title(format!("Rowlens {}", rowlens_updater::current_version()))
                .description(
                    "A fast, native database IDE for PostgreSQL, MySQL, SQL Server, SQLite, \
                     MongoDB and Redis.",
                )
                .ok_text("Close")
        });
    }

    /// Cmd+Shift+P: every menu command, searchable.
    fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        let items = crate::menus::command_entries(cfg!(target_os = "macos"))
            .into_iter()
            .map(|(label, menu, action)| {
                // Looked up now: once the dialog is open, focus is outside
                // the workspace and its shortcuts are not in scope.
                let hint = shortcut_text(window, action.as_ref(), cx);
                let ws = ws.clone();
                PaletteItem::new(label, menu, move |window, cx| {
                    // The action goes to the focused element's ancestors, and
                    // right after the dialog closes focus may not be back in
                    // the workspace yet: put it there first.
                    ws.update(cx, |ws, cx| ws.focus.focus(window, cx)).ok();
                    window.dispatch_action(action.boxed_clone(), cx)
                })
                .hint(hint)
            })
            .collect();
        palette::open(items, "Type a command…", "No commands", window, cx);
    }

    /// Cmd+P: jump to a table or view of a connected database, or to a saved
    /// query. Only schemas already loaded are searched (the explorer loads a
    /// schema when it is expanded).
    fn open_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        let mut items = Vec::new();

        let mut slots: Vec<&ConnectionSlot> =
            self.slots.values().filter(|s| s.is_connected()).collect();
        slots.sort_by_key(|s| s.config().display_name());
        for slot in slots {
            let conn_name = slot.config().display_name();
            for (database, catalog) in slot.databases.read(cx).loaded_catalogs(cx) {
                let scope = match &database {
                    Some(db) => format!("{conn_name} · {db}"),
                    None => conn_name.clone(),
                };
                for (schema, table, view) in palette::catalog_tables(&catalog) {
                    let kind = if view { "view" } else { "table" };
                    let detail = if schema.is_empty() {
                        format!("{kind} · {scope}")
                    } else {
                        format!("{kind} · {scope} · {schema}")
                    };
                    let (ws, conn_id, database) = (ws.clone(), slot.id.clone(), database.clone());
                    let (schema_name, table_name) = (schema, table.clone());
                    items.push(PaletteItem::new(table, detail, move |window, cx| {
                        ws.update(cx, |ws, cx| {
                            ws.open_table(
                                &conn_id,
                                database.clone(),
                                &schema_name,
                                &table_name,
                                window,
                                cx,
                            )
                        })
                        .ok();
                    }));
                }
            }
        }

        if let Ok(store) = crate::bookmarks::load() {
            for bookmark in store.bookmarks {
                let mut detail = String::from("saved query");
                for part in [&bookmark.folder, &bookmark.connection_name]
                    .into_iter()
                    .flatten()
                {
                    detail.push_str(" · ");
                    detail.push_str(part);
                }
                let ws = ws.clone();
                items.push(PaletteItem::new(
                    bookmark.name.clone(),
                    detail,
                    move |window, cx| {
                        let spec = OpenConsole {
                            conn_id: bookmark.connection_id.clone(),
                            title: Some(bookmark.name.clone()),
                            sql: bookmark.sql.clone(),
                            reuse: Reuse::NewTab,
                            ..Default::default()
                        };
                        ws.update(cx, |ws, cx| {
                            ws.open_console(spec, window, cx);
                        })
                        .ok();
                    },
                ));
            }
        }

        palette::open(
            items,
            "Go to a table, view or saved query…",
            "Nothing to open yet. Connect and expand a schema in the Explorer, or save a query with Ctrl+D.",
            window,
            cx,
        );
    }

    /// A tool picked from the Tools menu. The SQL tools need a SQL
    /// connection; the menu cannot grey items out, so say why nothing opens.
    fn run_menu_tool(
        &mut self,
        open: OpenTool,
        sql_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sql_only && !self.active_is_sql() {
            window.push_notification(
                Notification::warning(
                    "This tool works with SQL databases only. Switch to a SQL connection first.",
                ),
                cx,
            );
            return;
        }
        open(self, window, cx);
    }

    /// Work in `database` of the active connection: a plain console of that
    /// connection switches to it; a console opened for a table keeps its
    /// database (its SQL names that table), and a console of another
    /// connection is left alone, so another console of `database` is shown,
    /// or a new one is opened.
    pub fn focus_database(
        &mut self,
        database: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let database = Some(database);
        let conn = self.active_conn.clone();
        let on_conn = |c: &ConsoleTab| conn.is_some() && c.slot_id == conn;
        if let Some(console) = self.active_console().cloned().filter(|c| {
            let c = c.read(cx);
            c.table.is_none() && on_conn(c)
        }) {
            console.update(cx, |c, cx| c.set_database(database, window, cx));
        } else {
            let fits = |c: &Entity<ConsoleTab>, cx: &App| {
                let c = c.read(cx);
                c.table.is_none() && on_conn(c) && c.effective_database(cx) == database
            };
            match self.consoles.iter().position(|c| fits(c, cx)) {
                Some(ix) => self.activate(ix, cx),
                None => {
                    self.add_console(None, "", None, window, cx);
                    if let Some(console) = self.active_console().cloned() {
                        console.update(cx, |c, cx| c.set_database(database, window, cx));
                    }
                }
            }
        }
        self.sync_focus(cx);
    }

    /// ER Diagram reverse-engineered from `database` (or the default one).
    pub fn open_diagram_for(
        &mut self,
        database: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ctx) = self.require_tool_context(window, cx) else {
            return;
        };
        // One diagram tab per database (each keeps its own layout).
        let default = ctx.databases.read(cx).default_name().map(str::to_owned);
        let database = database.filter(|d| Some(d) != default.as_ref());
        let (key, title) = match &database {
            Some(db) => (format!("er-diagram:{db}"), format!("ER Diagram · {db}")),
            None => ("er-diagram".to_owned(), "ER Diagram".to_owned()),
        };
        let tool = SavedTool {
            database: database.clone(),
            ..SavedTool::new("er-diagram", key, title)
        };
        self.open_tool(tool, window, cx, move |window, cx| {
            cx.new(|cx| DiagramPanel::new(ctx, database, window, cx))
        });
    }

    /// Server dashboard: real-time metrics, sessions, locks, prepared xacts & config.
    pub fn open_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dashboard_for(None, window, cx);
    }

    /// Dashboard scoped to `database` (or server-wide when `None`).
    pub fn open_dashboard_for(
        &mut self,
        database: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ctx) = self.require_tool_context(window, cx) else {
            return;
        };
        let (key, title) = match &database {
            Some(db) => (format!("dashboard:{db}"), format!("Dashboard · {db}")),
            None => ("dashboard".to_owned(), "Dashboard".to_owned()),
        };
        let tool = SavedTool {
            database: database.clone(),
            ..SavedTool::new("dashboard", key, title)
        };
        self.open_tool(tool, window, cx, move |window, cx| {
            cx.new(|cx| DashboardPanel::new(ctx, database, window, cx))
        });
    }

    pub fn open_dump(&mut self, req: DumpRequest, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ctx) = self.require_tool_context(window, cx) else {
            return;
        };
        // One tab per thing to dump: another table is another tab, not the
        // selection of the first one.
        let key = format!(
            "dump:{}\u{1f}{}\u{1f}{}",
            req.database.as_deref().unwrap_or("default"),
            req.schema.as_deref().unwrap_or_default(),
            req.tables.join("\u{1f}")
        );
        let title = match (req.tables.as_slice(), &req.schema) {
            ([table], _) => format!("Dump {table}"),
            (_, Some(schema)) => format!("Dump {schema}"),
            _ => "Dump / Backup".to_owned(),
        };
        let tool = SavedTool {
            database: req.database.clone(),
            schema: req.schema.clone(),
            tables: req.tables.clone(),
            ..SavedTool::new("dump", key, title)
        };
        self.open_tool(tool, window, cx, move |window, cx| {
            cx.new(|cx| DumpPanel::new(ctx, req, window, cx))
        });
    }

    pub fn open_restore(
        &mut self,
        req: RestoreRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ctx) = self.require_tool_context(window, cx) else {
            return;
        };
        let key = format!("restore:{}", req.database.as_deref().unwrap_or("default"));
        let tool = SavedTool {
            database: req.database.clone(),
            ..SavedTool::new("restore", key, "Restore")
        };
        self.open_tool(tool, window, cx, move |window, cx| {
            cx.new(|cx| RestorePanel::new(ctx, req, window, cx))
        });
    }

    /// SQL from a tool: into a new console named `title`, or the active one.
    fn sql_to_console(
        &mut self,
        title: Option<String>,
        sql: String,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match title {
            Some(title) => self.add_console(Some(title), "", None, window, cx),
            None => {
                self.active_tool = None;
                if self.active_console().is_none() {
                    self.add_console(None, "", None, window, cx);
                }
            }
        }
        if let Some(console) = self.active_console().cloned() {
            console.update(cx, |c, cx| {
                c.insert_statement(&sql, window, cx);
                if run {
                    c.run_statement(window, cx);
                }
                c.focus_editor(window, cx);
            });
        }
        cx.notify();
    }

    fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        self.autosave = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_consoles(cx)).ok();
        }));
    }

    fn save_consoles(&mut self, cx: &mut Context<Self>) {
        let saved = self.saved_consoles(cx);
        cx.background_spawn(async move {
            if let Err(e) = saved.save(&SavedConsoles::default_path()) {
                tracing::warn!("cannot save consoles: {e}");
            }
        })
        .detach();
    }

    /// The tool tabs the next start can open again.
    fn saved_tools(&self) -> Vec<SavedTool> {
        let restorable = |tab: &TabKey| match tab {
            TabKey::Console(_) => None,
            TabKey::Tool(key) => {
                let ix = self.tools.iter().position(|t| t.key == *key)?;
                let tool = &self.tools[ix];
                let connection = match &tool.conn_id {
                    Some(id) => Some(self.connection_identity(Some(id))?),
                    None => None,
                };
                (!tool.saved.kind.is_empty()).then(|| SavedTool {
                    title: tool.title.to_string(),
                    shown: self.active_tool == Some(ix),
                    connection,
                    ..tool.saved.clone()
                })
            }
        };
        // The place counts only the tabs that come back.
        let mut place = 0;
        let mut out = Vec::new();
        for tab in self.tab_order.iter() {
            match restorable(tab) {
                Some(tool) => out.push(SavedTool { place, ..tool }),
                None if matches!(tab, TabKey::Tool(_)) => continue,
                None => {}
            }
            place += 1;
        }
        out
    }

    fn saved_consoles(&self, cx: &App) -> SavedConsoles {
        SavedConsoles {
            active: self.active,
            consoles: self
                .consoles
                .iter()
                .map(|c| {
                    let c = c.read(cx);
                    SavedConsole {
                        title: c.title.to_string(),
                        text: c.text(cx),
                        database: c.database(),
                        table: c.table.clone(),
                        filter: c.table_filters(cx).map(|f| f.0).unwrap_or_default(),
                        order: c.table_filters(cx).map(|f| f.1).unwrap_or_default(),
                        connection: c.connection.clone(),
                        pinned: c.binding() == DbBinding::Pinned,
                    }
                })
                .collect(),
            tools: self.saved_tools(),
        }
    }

    // ----- data source ----------------------------------------------------

    fn open_manager(
        &mut self,
        id: Option<String>,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unsaved: Vec<ConnectionConfig> = self
            .adhoc_order
            .iter()
            .filter_map(|id| self.slots.get(id))
            .map(|slot| slot.config().clone())
            .collect();
        self.manager.update(cx, |m, cx| {
            m.set_unsaved(unsaved, cx);
            m.show(id, window, cx);
            if let Some(e) = error {
                m.set_status_error(e, cx);
            }
        });
        let manager = self.manager.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Connections")
                .w(px(900.))
                .child(manager.clone())
        });
    }

    fn connect_by_id(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.connections.read(cx).get(id).cloned() else {
            return;
        };
        if config.kind.is_networked() && !config.remember_password {
            let msg = "Enter the password, then Save & Connect.".to_string();
            return self.open_manager(Some(id.to_owned()), Some(msg), window, cx);
        }
        let secrets = self.connections.read(cx).secrets();
        let id_owned = slot_id(&config);
        self.active_conn = Some(id_owned.clone());
        let started = {
            let slot = self.ensure_slot(config.clone(), cx);
            slot.state = SourceState::Connecting(config.display_name());
            slot.generation
        };
        self.sync_explorer_slots(cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let resolved = connections::resolve_password(config, secrets).await;
            this.update_in(cx, |this, window, cx| {
                // Disconnected (or removed) while the password was looked up.
                let current = this.slots.get(&id_owned).is_some_and(|s| {
                    s.generation == started && matches!(s.state, SourceState::Connecting(_))
                });
                if !current {
                    return;
                }
                match resolved {
                    Ok(config) => this.connect_with(config, window, cx),
                    Err(e) => {
                        if let Some(slot) = this.slots.get_mut(&id_owned) {
                            // The full text is for the log; the screen gets one sentence.
                            tracing::warn!("connection failed: {e}");
                            slot.state = SourceState::Failed(e.user_message());
                        }
                        this.sync_explorer_slots(cx);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn toggle_show_all(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut config) = self.connections.read(cx).get(id).cloned() else {
            return;
        };
        let connected = self.slots.get(id).is_some_and(|s| s.is_connected());
        // Showing other databases reconnects the slot, which would roll back
        // an open transaction without asking.
        if connected && !self.open_transactions(id, cx).is_empty() {
            window.push_notification(
                Notification::warning(
                    "Commit or roll back the open transaction first, then change which databases are shown.",
                ),
                cx,
            );
            return;
        }
        config.show_all_databases = !config.show_all_databases;
        if let Err(e) = self
            .connections
            .update(cx, |c, cx| c.save(config.clone(), cx))
        {
            window.push_notification(Notification::error(e), cx);
            return;
        }
        if connected {
            self.connect_by_id(id, window, cx);
        } else {
            self.sync_explorer_slots(cx);
        }
    }

    fn connect_with(
        &mut self,
        config: ConnectionConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = slot_id(&config);
        self.disconnect_slot_now(&id, window, cx);
        self.active_conn = Some(id.clone());
        let started = {
            let slot = self.ensure_slot(config.clone(), cx);
            slot.config = config.clone();
            slot.state = SourceState::Connecting(config.display_name());
            slot.generation
        };
        self.sync_explorer_slots(cx);
        cx.notify();

        let trust = settings(cx).ssh.trust_new_hosts;
        cx.spawn_in(window, async move |this, cx| {
            let result = Source::establish(config, trust).await;
            this.update_in(cx, |this, window, cx| {
                // Disconnected, removed or connected again while this attempt
                // ran: its result (and its session) is dropped.
                let current = this.slots.get(&id).is_some_and(|s| {
                    s.generation == started && matches!(s.state, SourceState::Connecting(_))
                });
                if !current {
                    tracing::info!("dropping a stale connection attempt");
                    return;
                }
                match result {
                    Ok(established) => {
                        let source = established.source;
                        let version = established.version;
                        let meta = established.conn;
                        tracing::info!("connected to {} ({version})", source.display_target());
                        if let Some(fingerprint) = established.new_host_key {
                            window.push_notification(
                                Notification::info(format!(
                                    "New SSH host {} trusted and remembered.\nKey: {fingerprint}",
                                    source.ssh_label().unwrap_or_default()
                                )),
                                cx,
                            );
                        }
                        let Some(slot) = this.slots.get_mut(&id) else {
                            return;
                        };
                        let databases = slot.databases.clone();
                        databases.update(cx, |d, cx| {
                            d.set_source(Some((source.clone(), meta.clone())), cx)
                        });
                        slot.generation += 1;
                        let generation = slot.generation;
                        let config = ConnectionConfig::clone(&source);
                        slot.config = config.clone();
                        slot.state = SourceState::Connected {
                            source: source.clone(),
                            version,
                            meta: meta.clone(),
                        };

                        let identity = source.identity();
                        let only_connected =
                            this.slots.values().filter(|s| s.is_connected()).count() == 1;
                        for console in &this.consoles {
                            let source = source.clone();
                            let databases = databases.clone();
                            let id = id.clone();
                            console.update(cx, |c, cx| {
                                let matches_slot = c.slot_id.as_deref() == Some(id.as_str());
                                let matches_ident = c.slot_id.is_none()
                                    && c.connection.as_deref() == Some(&identity);
                                let adopt_unbound = c.slot_id.is_none()
                                    && c.connection.is_none()
                                    && only_connected
                                    && !c.is_table_view();
                                if matches_slot || matches_ident || adopt_unbound {
                                    c.slot_id = Some(id);
                                    c.connection = Some(identity.clone());
                                    c.set_databases(databases, cx);
                                    let kind = source.kind;
                                    c.set_source(Some(source), cx);
                                    if let Some(style) = crate::tools::command_style(kind) {
                                        let json = style == rowlens_sql::CommandStyle::Json;
                                        c.replace_untouched(
                                            WELCOME_SQL,
                                            &welcome_commands(json),
                                            window,
                                            cx,
                                        );
                                    }
                                    if c.shows_other_connection(&identity, cx) {
                                        c.note_other_connection(cx);
                                    } else if c.needs_reload(cx) {
                                        c.refresh_table(window, cx);
                                    }
                                }
                            });
                        }
                        this.watch_connection(id.clone(), generation, meta, config, window, cx);
                        this.sync_explorer_slots(cx);
                        this.sync_focus(cx);
                    }
                    Err(e) => {
                        if let Some(slot) = this.slots.get_mut(&id) {
                            // The full text is for the log; the screen gets one sentence.
                            tracing::warn!("connection failed: {e}");
                            slot.state = SourceState::Failed(e.user_message());
                        }
                        this.sync_explorer_slots(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Watch a slot's explorer session without sending anything (so no server
    /// idle timer is reset). Once it is found closed, reconnect that slot.
    fn watch_connection(
        &mut self,
        id: String,
        mut generation: u64,
        meta: Arc<dyn Connection>,
        config: ConnectionConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(5);
        const ATTEMPTS: u32 = 12;
        cx.spawn_in(window, async move |this, cx| {
            let mut ticks = 0u32;
            while !meta.is_closed() {
                cx.background_executor().timer(EVERY).await;
                // Only PostgreSQL notices a lost connection by itself; the
                // others find out when they next use the socket.
                ticks += 1;
                if ticks.is_multiple_of(3)
                    && matches!(
                        meta.kind(),
                        rowlens_core::DriverKind::MySql | rowlens_core::DriverKind::SqlServer
                    )
                {
                    let conn = meta.clone();
                    let ping = crate::runtime::run(async move { conn.ping().await });
                    let timeout = cx.background_executor().timer(EVERY);
                    futures::pin_mut!(ping, timeout);
                    // No answer in time says nothing: a long statement may
                    // hold the session.
                    let _ = futures::future::select(ping, timeout).await;
                }
                let current = this.update(cx, |this, _| {
                    this.slots
                        .get(&id)
                        .is_some_and(|s| s.generation == generation)
                });
                if !matches!(current, Ok(true)) {
                    return;
                }
            }
            tracing::info!("connection to {} lost", config.display_target());
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
            let mut attempts = 0;
            loop {
                cx.background_executor().timer(EVERY).await;
                let next = this.update_in(cx, |this, window, cx| {
                    let Some(slot) = this.slots.get(&id) else {
                        return false;
                    };
                    if slot.generation != generation {
                        return false;
                    }
                    match slot.state {
                        SourceState::Connecting(_) => return true,
                        SourceState::Connected { .. } | SourceState::Failed(_) => {}
                        SourceState::Disconnected => return false,
                    }
                    if attempts >= ATTEMPTS {
                        return false;
                    }
                    let busy = this.consoles.iter().any(|c| {
                        let c = c.read(cx);
                        c.slot_id.as_deref() == Some(id.as_str()) && c.in_transaction()
                    });
                    if busy {
                        return true;
                    }
                    attempts += 1;
                    tracing::info!(
                        "reconnecting {} (attempt {attempts})",
                        config.display_target()
                    );
                    this.connect_with(config.clone(), window, cx);
                    generation = this
                        .slots
                        .get(&id)
                        .map(|s| s.generation)
                        .unwrap_or(generation);
                    true
                });
                if !matches!(next, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Disconnect a slot, confirming first if any of its consoles holds an open transaction.
    fn disconnect_slot(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_transactions(id, cx);
        if open.is_empty() {
            return self.disconnect_slot_now(id, window, cx);
        }
        let this = cx.entity().downgrade();
        let id = id.to_owned();
        let names = open.join(", ");
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            let id = id.clone();
            alert
                .ok_variant(ButtonVariant::Danger)
                .title("Uncommitted transactions")
                .description(format!("Open transactions in {names} will be rolled back."))
                .show_cancel(true)
                .ok_text("Roll back and disconnect")
                .on_ok(move |_, window, cx| {
                    this.update(cx, |ws, cx| ws.disconnect_slot_now(&id, window, cx))
                        .ok();
                    true
                })
        });
    }

    fn disconnect_slot_now(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) {
        self.release_slot(id, cx);
        self.sync_explorer_slots(cx);
        self.sync_focus(cx);
        cx.notify();
    }

    /// Titles of the consoles on slot `id` that hold an open transaction.
    fn open_transactions(&self, id: &str, cx: &App) -> Vec<SharedString> {
        self.consoles
            .iter()
            .map(|c| c.read(cx))
            .filter(|c| c.slot_id.as_deref() == Some(id) && c.in_transaction())
            .map(|c| c.title.clone())
            .collect()
    }

    /// Close slot `id`'s sessions and stop its watcher, without touching the tree.
    fn release_slot(&mut self, id: &str, cx: &mut Context<Self>) {
        for console in &self.consoles {
            console.update(cx, |c, cx| {
                if c.slot_id.as_deref() == Some(id) {
                    c.set_source(None, cx);
                }
            });
        }
        if let Some(slot) = self.slots.get_mut(id) {
            slot.state = SourceState::Disconnected;
            slot.generation += 1;
            slot.databases.update(cx, |d, cx| d.set_source(None, cx));
        }
        self.explorer.update(cx, |e, cx| e.reset_connection(id, cx));
    }

    /// An open ad-hoc connection was saved: move its live session, consoles
    /// and focus to the saved connection, so the tree shows it once.
    fn adopt_slot(&mut self, adhoc: &str, config: ConnectionConfig, cx: &mut Context<Self>) {
        let Some(mut slot) = self.slots.remove(adhoc) else {
            return;
        };
        self.adhoc_order.retain(|id| id != adhoc);
        let new_id = slot_id(&config);
        // The saved list may already have made an empty slot for it.
        if let Some(empty) = self.slots.remove(&new_id) {
            empty.databases.update(cx, |d, cx| d.set_source(None, cx));
        }
        slot.id = new_id.clone();
        let identity = config.identity();
        slot.config = config;
        self.slots.insert(new_id.clone(), slot);
        for console in &self.consoles {
            console.update(cx, |c, _| {
                if c.slot_id.as_deref() == Some(adhoc) {
                    c.slot_id = Some(new_id.clone());
                    // Restored next time by the saved connection's identity.
                    c.connection = Some(identity.clone());
                }
            });
        }
        for tool in &mut self.tools {
            if tool.conn_id.as_deref() == Some(adhoc) {
                tool.conn_id = Some(new_id.clone());
            }
        }
        if self.active_conn.as_deref() == Some(adhoc) {
            self.active_conn = Some(new_id.clone());
        }
        self.explorer
            .update(cx, |e, cx| e.rename_connection(adhoc, &new_id, cx));
        self.sync_explorer_slots(cx);
        self.sync_focus(cx);
        cx.notify();
    }

    fn ensure_slot(
        &mut self,
        config: ConnectionConfig,
        cx: &mut Context<Self>,
    ) -> &mut ConnectionSlot {
        let id = slot_id(&config);
        if config.id.is_empty() && !self.adhoc_order.contains(&id) {
            self.adhoc_order.push(id.clone());
        }
        self.slots
            .entry(id.clone())
            .or_insert_with(|| ConnectionSlot {
                id,
                config,
                state: SourceState::Disconnected,
                databases: cx.new(Databases::new),
                generation: 0,
            })
    }

    fn active_slot(&self) -> Option<&ConnectionSlot> {
        self.active_conn
            .as_deref()
            .and_then(|id| self.slots.get(id))
    }

    /// The active connection speaks SQL (true when there is none).
    fn active_is_sql(&self) -> bool {
        self.active_slot()
            .is_none_or(|slot| slot.config().kind.is_sql())
    }

    fn active_source(&self) -> Option<&Arc<Source>> {
        self.active_slot()?.source()
    }

    fn active_config(&self) -> Option<&ConnectionConfig> {
        let slot = self.active_slot()?;
        slot.is_connected().then(|| slot.config())
    }

    fn active_databases(&self) -> Entity<Databases> {
        self.active_slot()
            .map(|s| s.databases.clone())
            .unwrap_or_else(|| self.empty_databases.clone())
    }

    /// Read-only and the environment protect data, but an open session keeps
    /// the settings it was opened with: say so where they were saved.
    fn tell_pending_safety(&mut self, cx: &mut Context<Self>) {
        for (id, slot) in &self.slots {
            let Some(live) = slot.source() else {
                continue;
            };
            let message = self
                .connections
                .read(cx)
                .get(id)
                .and_then(|saved| crate::slots::pending_safety(live, saved));
            if let Some(message) = message {
                self.manager
                    .update(cx, |m, cx| m.tell_pending(id, message, cx));
            }
        }
    }

    fn sync_explorer_slots(&mut self, cx: &mut Context<Self>) {
        let saved: Vec<ConnectionConfig> = self
            .connections
            .read(cx)
            .list()
            .into_iter()
            .cloned()
            .collect();
        // A saved connection that was deleted: close its session (and its
        // watcher) and drop the slot, since its row is gone from the tree.
        let stale: Vec<String> = self
            .slots
            .keys()
            .filter(|id| {
                !self.adhoc_order.contains(id) && !saved.iter().any(|c| &slot_id(c) == *id)
            })
            .cloned()
            .collect();
        for id in &stale {
            self.release_slot(id, cx);
            // Its consoles stay open, detached: the connection is gone.
            for console in &self.consoles {
                console.update(cx, |c, _| {
                    if c.slot_id.as_deref() == Some(id.as_str()) {
                        c.slot_id = None;
                        c.connection = None;
                    }
                });
            }
            self.slots.remove(id);
            if self.active_conn.as_deref() == Some(id.as_str()) {
                self.active_conn = None;
            }
        }
        if !stale.is_empty() {
            self.sync_focus(cx);
        }
        let mut out = Vec::with_capacity(saved.len() + self.adhoc_order.len());
        for cfg in saved {
            let slot = self.ensure_slot(cfg.clone(), cx);
            slot.config = cfg;
            out.push(snapshot_slot(slot, false));
        }
        for id in &self.adhoc_order {
            if let Some(slot) = self.slots.get(id) {
                out.push(snapshot_slot(slot, true));
            }
        }
        let active = self.active_conn.clone();
        let load_error = self.connections.read(cx).load_error.clone();
        self.explorer.update(cx, |e, cx| {
            e.set_load_error(load_error, cx);
            e.set_slots(out, active, cx)
        });
        for console in &self.consoles {
            let connecting = console.read(cx).slot_id.as_ref().is_some_and(|id| {
                self.slots
                    .get(id)
                    .is_some_and(|s| matches!(s.state, SourceState::Connecting(_)))
            });
            console.update(cx, |c, cx| c.set_connecting(connecting, cx));
        }
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_panel.update(cx, |p, cx| p.show(window, cx));
        self.open_settings_dialog(window, cx);
    }

    /// Settings, scrolled to the AI assistant section (from the assistant).
    fn open_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_panel
            .update(cx, |p, cx| p.show_ai(window, cx));
        self.open_settings_dialog(window, cx);
    }

    fn open_settings_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.settings_panel.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title("Settings").w(px(640.)).child(panel.clone())
        });
    }

    /// Remember the window size (debounced) for the next start.
    fn schedule_window_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let maximized = window.is_maximized();
        let size = window.bounds().size;
        self.window_save = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(WINDOW_SAVE_DELAY).await;
            cx.update(|cx| {
                let mut current = settings(cx).clone();
                let (width, height) = match (maximized, current.window) {
                    // Keep the last normal size while maximized.
                    (true, Some(w)) => (w.width, w.height),
                    _ => (f32::from(size.width), f32::from(size.height)),
                };
                let state = rowlens_config::WindowState {
                    width,
                    height,
                    maximized,
                };
                if current.window != Some(state) {
                    current.window = Some(state);
                    cx.set_global(settings::AppSettings(current));
                    settings::save_in_background(cx);
                }
            });
        }));
    }

    fn open_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connection_id = self.active_config().map(|c| c.id.clone());
        let panel = self.history_panel.clone();
        // Open first: the dialog remembers what had focus, to give it back on
        // close. `show` focuses the search box, which must not be that.
        window.open_dialog(cx, {
            let panel = panel.clone();
            move |dialog, _, _| {
                dialog
                    .title("Query History")
                    .w(px(960.))
                    .child(panel.clone())
            }
        });
        panel.update(cx, |p, cx| p.show(connection_id, window, cx));
    }

    /// Show the rows of one partition of `table`. On PostgreSQL a partition
    /// is a table of its own; MySQL reads it with `PARTITION (name)`.
    #[allow(clippy::too_many_arguments)]
    fn open_partition(
        &mut self,
        conn_id: &str,
        database: Option<String>,
        schema: &str,
        table: &str,
        partition: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.slots.get(conn_id) else {
            return;
        };
        if !slot.is_connected() {
            return;
        }
        let databases = slot.databases.clone();
        if databases.read(cx).kind() == Some(rowlens_core::DriverKind::Postgres) {
            // The name is schema-qualified when the partition lives elsewhere.
            let (part_schema, part_name) = partition.split_once('.').unwrap_or((schema, partition));
            self.open_table(conn_id, database, part_schema, part_name, window, cx);
            return;
        }
        let meta = databases.read(cx).default_metadata();
        let meta = meta.read(cx);
        let sql = format!(
            "SELECT * FROM {}.{} PARTITION ({}) LIMIT {}",
            meta.quote_ident(schema),
            meta.quote_ident(table),
            meta.quote_ident(partition),
            settings(cx).query.open_table_limit
        );
        self.active_conn = Some(conn_id.to_owned());
        self.open_console(
            OpenConsole {
                conn_id: Some(conn_id.to_owned()),
                database,
                binding: DbBinding::Pinned,
                title: Some(format!("{table} · {partition}")),
                sql,
                run: true,
                ..Default::default()
            },
            window,
            cx,
        );
    }

    /// Show a table's rows: in the existing tab for `(conn_id, database, table)`
    /// or in a new console bound to `conn_id`.
    /// Switch to the tab already showing `schema.table`, if there is one.
    fn show_open_table(
        &mut self,
        conn_id: &str,
        database: Option<&str>,
        schema: &str,
        table: &str,
        cx: &mut Context<Self>,
    ) {
        let key = format!("{schema}.{table}");
        let existing = self.consoles.iter().position(|c| {
            let c = c.read(cx);
            c.slot_id.as_deref() == Some(conn_id) && c.opened_for(database, &key, cx)
        });
        if let Some(ix) = existing {
            self.active_conn = Some(conn_id.to_owned());
            self.activate(ix, cx);
        }
    }

    fn open_table(
        &mut self,
        conn_id: &str,
        database: Option<String>,
        schema: &str,
        table: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.slots.get(conn_id) else {
            return;
        };
        if !slot.is_connected() {
            return;
        }
        let databases = slot.databases.clone();
        self.active_conn = Some(conn_id.to_owned());
        let meta = databases.read(cx).default_metadata();
        let meta = meta.read(cx);
        let limit = settings(cx).query.open_table_limit;
        let target = format!("{}.{}", meta.quote_ident(schema), meta.quote_ident(table));
        let kind = databases.read(cx).kind();
        let sql = if let Some(style) = kind.and_then(crate::tools::command_style) {
            // A collection or key is opened by name, there is no schema.
            rowlens_sql::browse_command(style, table, limit as usize)
        } else if kind == Some(rowlens_core::DriverKind::SqlServer) {
            format!("SELECT TOP {limit} * FROM {target}")
        } else {
            format!("SELECT * FROM {target} LIMIT {limit}")
        };
        let key = format!("{schema}.{table}");

        let existing = self.consoles.iter().position(|c| {
            let c = c.read(cx);
            c.slot_id.as_deref() == Some(conn_id) && c.opened_for(database.as_deref(), &key, cx)
        });
        if let Some(ix) = existing {
            self.activate(ix, cx);
            let console = self.consoles[ix].clone();
            if !console.read(cx).has_results(cx) {
                console.update(cx, |c, cx| c.run_sql(sql, window, cx));
            }
            return;
        }

        let clash = self.consoles.iter().any(|c| {
            let c = c.read(cx);
            c.table
                .as_deref()
                .is_some_and(|k| k != key && k.rsplit('.').next() == Some(table))
        });
        let title = if clash { key.clone() } else { table.to_owned() };
        self.add_console(Some(title), "", None, window, cx);
        if let Some(console) = self.active_console().cloned() {
            // The table data view pushes SQL filters and paging down to the
            // server: a collection or key opens as its browse command in a console.
            let as_console =
                settings(cx).query.open_tables_as_console || kind.is_some_and(|k| !k.is_sql());
            console.update(cx, |c, cx| {
                c.set_database(database, window, cx);
                // A table's console stays on the table's database.
                c.set_binding(DbBinding::Pinned, cx);
                if as_console {
                    c.table = Some(key);
                    c.insert_statement(&sql, window, cx);
                    c.run_sql(sql, window, cx);
                } else {
                    c.set_table_view(schema, table, "", "", window, cx);
                    c.refresh_table(window, cx);
                }
            });
        }
        self.sync_focus(cx);
        self.schedule_autosave(cx);
    }

    // ----- rendering ------------------------------------------------------

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ai_open = self.ai_open;

        h_flex()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("manage")
                    .cursor_pointer()
                    .small()
                    .ghost()
                    .icon(IconName::Database)
                    .label("Connections")
                    .tooltip("Add, edit or test saved connections")
                    .on_click(cx.listener(|this, _, window, cx| this.open_connections(window, cx))),
            )
            .child(
                Button::new("new-console-btn")
                    .cursor_pointer()
                    .small()
                    .ghost()
                    .icon(crate::icons::CONSOLE)
                    .label("New Console")
                    .tooltip(concat!("New console (", crate::primary_label!("T"), ")"))
                    .on_click(cx.listener(|this, _, window, cx| this.new_console(window, cx))),
            )
            .child(div().w_px().h_5().mx_1().bg(cx.theme().border))
            .child(
                Button::new("history")
                    .cursor_pointer()
                    .small()
                    .ghost()
                    .icon(IconName::Clock)
                    .label("History")
                    .tooltip(concat!(
                        "Query history (",
                        crate::primary_label!("Alt+E"),
                        ")"
                    ))
                    .on_click(cx.listener(|this, _, window, cx| this.open_history(window, cx))),
            )
            .child({
                let ws = cx.entity().downgrade();
                crate::pick::action_menu("tools-menu", crate::icons::TOOLS, "Tools").dropdown_menu(
                    move |mut menu, _, cx| {
                        // MongoDB and Redis have no SQL: every tool but the saved
                        // queries is greyed out for them instead of opening a
                        // panel that cannot work.
                        let sql = ws.upgrade().is_none_or(|ws| ws.read(cx).active_is_sql());
                        for (label, icon, open) in TOOL_ENTRIES {
                            if *label == "ER Diagram" {
                                // The tools of the active database follow.
                                menu = menu.separator();
                            }
                            let ws = ws.clone();
                            menu = menu.item(
                                PopupMenuItem::new(*label)
                                    .icon(*icon)
                                    .disabled(!sql && *label != "Saved queries")
                                    .on_click(move |_, window, cx| {
                                        ws.update(cx, |ws, cx| open(ws, window, cx)).ok();
                                    }),
                            );
                        }
                        menu
                    },
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("ai")
                    .cursor_pointer()
                    .small()
                    .outline()
                    .selected(ai_open)
                    .icon(IconName::Sparkles)
                    .label("AI Assistant")
                    .tooltip(concat!(
                        "Ask AI about the current statement (",
                        crate::primary_label!("I"),
                        ")"
                    ))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_ai_panel(window, cx))),
            )
            .child(
                Button::new("settings")
                    .cursor_pointer()
                    .small()
                    .ghost()
                    .icon(IconName::Settings)
                    .tooltip(concat!("Settings (", crate::primary_label!(","), ")"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.consoles.is_empty() && self.tools.is_empty() {
            return div().into_any_element();
        }
        let theme = cx.theme();
        let multi_conn = self.slots.values().filter(|s| s.is_connected()).count() > 1;
        let shown = self.shown_tab();
        let tabs: Vec<_> = self
            .tab_order
            .iter()
            .enumerate()
            .filter_map(|(place, tab)| {
                let active = shown.as_ref() == Some(tab);
                let (title, element) = match tab {
                    TabKey::Console(id) => {
                        let ix = self.console_ix(*id)?;
                        let title = self.consoles[ix].read(cx).title.clone();
                        (title, self.render_console_tab(ix, active, multi_conn, cx))
                    }
                    TabKey::Tool(key) => {
                        let ix = self.tools.iter().position(|t| t.key == *key)?;
                        let title = self.tools[ix].title.clone();
                        (title, self.render_tool_tab(ix, active, multi_conn, cx))
                    }
                };
                let drag = DraggedTab {
                    tab: tab.clone(),
                    from: place,
                    title,
                };
                Some(
                    element
                        .flex_shrink_0()
                        .on_drag(drag, |drag, _, _, cx| {
                            let title = drag.title.clone();
                            cx.new(|_| TabPreview(title))
                        })
                        .drag_over::<DraggedTab>(move |style, drag, _, cx| {
                            drop_edge(style, drag.from, place, cx.theme().primary)
                        })
                        .on_drop(cx.listener(move |this, drag: &DraggedTab, _, cx| {
                            cx.stop_propagation();
                            this.move_tab_to(&drag.tab, place, cx);
                        }))
                        .test_support(),
                )
            })
            .collect();

        // Bring a newly active tab into view (it may be past the right edge).
        if let Some(place) = shown.and_then(|tab| self.tab_order.position(&tab))
            && self.tab_shown.replace(Some(place)) != Some(place)
        {
            self.tab_scroll.scroll_to_item(place);
        }

        h_flex()
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.border)
            .min_w_0()
            .child(
                h_flex()
                    .id("console-tabs")
                    .flex_1()
                    .min_w_0()
                    .overflow_x_scroll()
                    .track_scroll(&self.tab_scroll)
                    .on_drag_move(
                        cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                            this.drag_tab_moved(event.event.position, cx)
                        }),
                    )
                    // Dropped after the last tab: move it to the end.
                    .on_drop(cx.listener(|this, drag: &DraggedTab, _, cx| {
                        this.move_tab_to(&drag.tab, usize::MAX, cx);
                    }))
                    .children(tabs),
            )
            .child(self.render_tab_list(cx))
            .into_any_element()
    }

    fn render_console_tab(
        &self,
        ix: usize,
        active: bool,
        multi_conn: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let console = &self.consoles[ix];
        let c = console.read(cx);
        let running = c.is_running();
        let in_tx = !running && c.in_transaction();
        let env_tag = c.source().and_then(|s| environment_tag(s.environment, cx));
        let switchable = c
            .slot_id
            .as_deref()
            .and_then(|id| self.slots.get(id))
            .is_some_and(|s| s.databases.read(cx).switchable());
        // `[connection · database]` as separate parts, so a long connection
        // name shortens first and the database after it stays readable.
        let scope: Option<(Option<String>, Option<String>)> = c.source().and_then(|s| {
            let name = s.display_name();
            match c.database() {
                Some(db) if multi_conn => Some((Some(name), Some(db.to_string()))),
                Some(db) if switchable => Some((None, Some(db.to_string()))),
                _ if multi_conn => Some((Some(name), None)),
                _ => None,
            }
        });
        // Hover shows everything, however long: title, connection, database.
        let full: SharedString = {
            let mut lines = vec![c.title.to_string()];
            if let Some(s) = c.source() {
                lines.push(format!("Connection: {}", s.display_name()));
            }
            if let Some(db) = c.database() {
                lines.push(format!("Database: {db}"));
            }
            lines.join("\n").into()
        };
        h_flex()
            .id(("console-tab", ix))
            .max_w(px(TAB_MAX_WIDTH))
            .overflow_hidden()
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx)
            })
            .gap_1()
            .pl_3()
            .pr_1()
            .py_1()
            .text_sm()
            .cursor_pointer()
            .border_r_1()
            .border_color(theme.border)
            .when(active, |this| this.bg(theme.background).font_semibold())
            .when(!active, |this| this.text_color(theme.muted_foreground))
            .children(env_tag)
            .when(running, |this| {
                this.child(Spinner::new().xsmall().color(theme.primary))
            })
            .when(in_tx, |this| {
                this.child(div().text_color(theme.warning).child("●"))
            })
            .child(div().min_w(px(48.)).truncate().child(c.title.clone()))
            .when_some(scope, |this, (conn, db)| {
                this.child(
                    h_flex()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("[")
                        .when_some(conn.clone(), |row, name| {
                            row.child(div().min_w_0().truncate().child(name))
                        })
                        .when(conn.is_some() && db.is_some(), |row| {
                            row.child(div().flex_shrink_0().px_1().child("·"))
                        })
                        .when_some(db, |row, db| {
                            row.child(div().min_w(px(32.)).truncate().child(db))
                        })
                        .child("]"),
                )
            })
            .child(
                Button::new(("close-console", ix))
                    .cursor_pointer()
                    .xsmall()
                    .ghost()
                    .icon(IconName::Close)
                    .tooltip("Close tab")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_console(ix, window, cx);
                    })),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.activate(ix, cx)))
            // Middle click closes the tab, as in a browser.
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_console(ix, window, cx)),
            )
    }

    fn render_tool_tab(
        &self,
        ix: usize,
        active: bool,
        multi_conn: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let tool = &self.tools[ix];
        let badge = tool.conn_badge.as_ref().filter(|_| multi_conn);
        h_flex()
            .id(("tool-tab", ix))
            .max_w(px(TAB_MAX_WIDTH))
            .overflow_hidden()
            .gap_1()
            .pl_3()
            .pr_1()
            .py_1()
            .text_sm()
            .cursor_pointer()
            .border_r_1()
            .border_color(theme.border)
            .when(active, |this| this.bg(theme.background).font_semibold())
            .when(!active, |this| this.text_color(theme.muted_foreground))
            .children(badge.and_then(|(_, env)| environment_tag(*env, cx)))
            .child(div().min_w(px(48.)).truncate().child(tool.title.clone()))
            .when(tool.dirty, |t| {
                t.child(div().size_1p5().rounded_full().bg(theme.warning))
            })
            .when_some(badge, |this, (name, _)| {
                this.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("[{name}]")),
                )
            })
            .child(
                Button::new(("close-tool", ix))
                    .cursor_pointer()
                    .xsmall()
                    .ghost()
                    .icon(IconName::Close)
                    .tooltip("Close tab")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_tool(ix, window, cx);
                    })),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.activate_tool(ix, cx)))
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tool(ix, window, cx)),
            )
    }

    /// Every open tab in one menu, so tabs scrolled past the edge of a
    /// narrow window stay one click away.
    fn render_tab_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown_tab();
        let tabs: Vec<(TabKey, SharedString, bool)> = self
            .tab_order
            .iter()
            .filter_map(|tab| {
                let title = match tab {
                    TabKey::Console(id) => {
                        self.consoles[self.console_ix(*id)?].read(cx).title.clone()
                    }
                    TabKey::Tool(key) => self.tools.iter().find(|t| t.key == *key)?.title.clone(),
                };
                Some((tab.clone(), title, shown.as_ref() == Some(tab)))
            })
            .collect();
        let this = cx.entity().downgrade();
        div()
            .flex_shrink_0()
            .px_1()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("all-tabs")
                    .cursor_pointer()
                    .xsmall()
                    .ghost()
                    .icon(IconName::ChevronDown)
                    .tooltip("All open tabs")
                    .dropdown_menu(move |mut menu, _, _| {
                        for (tab, title, active) in tabs.clone() {
                            let this = this.clone();
                            menu = menu.item(
                                PopupMenuItem::new(ellipsize(&title, 60))
                                    .checked(active)
                                    .on_click(move |_, _, cx| {
                                        this.update(cx, |ws, cx| ws.show_tab(&tab, cx)).ok();
                                    }),
                            );
                        }
                        menu
                    }),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut badges: Vec<(String, Hsla)> = Vec::new();
        let mut env_tag = None;
        let mut crumbs: Vec<(String, Option<String>)> = Vec::new();
        let mut suffix: Option<String> = None;
        let state = self.active_slot().map(|s| &s.state);
        let connecting = matches!(state, Some(SourceState::Connecting(_)));
        let (text, color): (String, Hsla) = match state {
            None | Some(SourceState::Disconnected) => {
                ("Disconnected".into(), theme.muted_foreground)
            }
            Some(SourceState::Connecting(name)) => {
                (format!("Connecting to {name}…"), theme.muted_foreground)
            }
            Some(SourceState::Connected {
                source,
                version,
                meta,
            }) => {
                let config: &ConnectionConfig = source.as_ref();
                let active_console = self.active_console().map(|c| c.read(cx));
                // The tab's database only when the tab works on this
                // connection: with two connections open, the selected one
                // may differ from the tab's, and its database must not be
                // shown under the other's name.
                let own_tab = active_console
                    .is_some_and(|c| c.slot_id.is_some() && c.slot_id == self.active_conn);
                let db = if own_tab {
                    active_console.and_then(|c| c.effective_database(cx))
                } else {
                    self.active_conn
                        .as_deref()
                        .and_then(|id| self.explorer.read(cx).working_db(id))
                };
                let conn_id = (!config.id.is_empty()).then(|| config.id.clone());
                if let Some(ssh) = source.ssh_label() {
                    badges.push((format!("SSH {ssh}"), theme.info));
                }
                env_tag = environment_tag(config.environment, cx);
                if config.read_only {
                    badges.push(("READ-ONLY".into(), theme.muted_foreground));
                }
                if meta.is_closed() {
                    let text = format!(
                        "● {} — connection lost; reconnecting…",
                        config.display_name()
                    );
                    (text, theme.warning)
                } else {
                    let name = config.display_name();
                    if let Some(db) = db.map(|db| short_database_name(&db))
                        && db != name
                    {
                        crumbs.push((name, conn_id));
                        crumbs.push((db, None));
                    } else {
                        crumbs.push((name, conn_id));
                    }
                    // The tab's table, unless its rows came from another
                    // connection (a tab restored from an earlier session).
                    // (A tab opened from a URL also belongs to its saved twin.)
                    let foreign = active_console.is_some_and(|c| {
                        c.table.is_some()
                            && c.connection.as_deref().is_some_and(|ident| {
                                ident != config.identity() && ident != adhoc_identity(config)
                            })
                    });
                    if let Some(table) = active_console
                        .filter(|_| !foreign)
                        .and_then(|c| c.table.clone())
                    {
                        crumbs.push((table, None));
                    }
                    suffix = Some(if foreign {
                        format!("— {version} · this tab is from another connection")
                    } else {
                        format!("— {version}")
                    });
                    (String::new(), theme.success)
                }
            }
            Some(SourceState::Failed(e)) => (e.clone(), theme.danger),
        };
        h_flex()
            .gap_2()
            .px_3()
            .py_1()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .text_xs()
            .children(env_tag)
            .children(badges.into_iter().map(|(label, color)| {
                div()
                    .px_1p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(color)
                    .text_color(crate::contrast::text(color, cx))
                    .font_semibold()
                    .child(label)
            }))
            .when(crumbs.is_empty(), |this| {
                this.child(
                    h_flex()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .when(connecting, |row| {
                            row.child(Spinner::new().xsmall().color(theme.primary))
                        })
                        .child(
                            div()
                                .text_color(crate::contrast::text(color, cx))
                                .truncate()
                                .child(text),
                        ),
                )
            })
            .when(!crumbs.is_empty(), |this| {
                let mut row = h_flex().gap_1().items_center().min_w_0();
                // Only the dot is green; the names are plain text.
                row = row.child(div().text_color(color).child("●"));
                for (ix, (label, conn_id)) in crumbs.into_iter().enumerate() {
                    if ix > 0 {
                        row = row.child(div().text_color(theme.muted_foreground).child("›"));
                    }
                    // Long names shorten (the connection first), so the
                    // database and table after them stay visible.
                    let btn = div()
                        .id(("status-crumb", ix))
                        .when(ix == 0, |d| d.min_w_0().max_w(px(280.)))
                        .when(ix > 0, |d| d.flex_shrink_0().max_w(px(280.)))
                        .truncate()
                        .cursor_pointer()
                        .text_color(theme.foreground)
                        .hover(|s| s.underline())
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(id) = conn_id.clone() {
                                this.open_manager(Some(id), None, window, cx);
                            } else {
                                this.explorer.update(cx, |e, cx| e.locate_active(cx));
                            }
                        }));
                    row = row.child(btn);
                }
                if let Some(ver) = suffix {
                    row = row.child(
                        div()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(ver),
                    );
                }
                this.child(row)
            })
            .child(div().flex_1())
            .child(self.render_status_update(cx))
    }

    fn render_status_update(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let Some(updater) = cx
            .try_global::<crate::updater::AppUpdater>()
            .map(|g| g.0.clone())
        else {
            return div().into_any_element();
        };
        let state = updater.read(cx).state().clone();
        let current = rowlens_updater::current_version();

        match state {
            crate::updater::UpdateState::Checking => h_flex()
                .gap_1()
                .items_center()
                .text_color(theme.muted_foreground)
                .child(Spinner::new().xsmall().color(theme.primary))
                .child("Checking for updates…")
                .into_any_element(),
            crate::updater::UpdateState::Available(rel) => Button::new("status-update-now")
                .cursor_pointer()
                .xsmall()
                .primary()
                .icon(crate::icons::DUMP)
                .label(format!("Update to v{}", rel.version))
                .tooltip("Download and install the new version, then restart Rowlens")
                .on_click(move |_, window, cx| {
                    crate::updater::request_install(&updater, window, cx);
                })
                .into_any_element(),
            crate::updater::UpdateState::Downloading {
                downloaded, total, ..
            } => {
                let progress = match total {
                    Some(t) if t > 0 => {
                        let pct = (downloaded.saturating_mul(100) / t).min(100);
                        format!("Updating… {pct}%")
                    }
                    _ => format!("Updating… {}", crate::updater::format_bytes(downloaded)),
                };
                h_flex()
                    .gap_1()
                    .items_center()
                    .text_color(theme.primary)
                    .child(Spinner::new().xsmall().color(theme.primary))
                    .child(progress)
                    .into_any_element()
            }
            crate::updater::UpdateState::UpToDate => Button::new("status-check-updates")
                .cursor_pointer()
                .xsmall()
                .ghost()
                .icon(crate::icons::REFRESH)
                .label(format!("v{current} • Up to date"))
                .tooltip("Check for updates again")
                .on_click(move |_, _, cx| {
                    updater.update(cx, |u, cx| u.check(true, cx));
                })
                .into_any_element(),
            crate::updater::UpdateState::NoReleases => Button::new("status-check-updates")
                .cursor_pointer()
                .xsmall()
                .ghost()
                .icon(crate::icons::REFRESH)
                .label(format!("v{current} • No releases yet"))
                .tooltip("Check for updates")
                .on_click(move |_, _, cx| {
                    updater.update(cx, |u, cx| u.check(true, cx));
                })
                .into_any_element(),
            crate::updater::UpdateState::Error(_) => Button::new("status-check-updates")
                .cursor_pointer()
                .xsmall()
                .ghost()
                .icon(crate::icons::REFRESH)
                .label(format!("v{current} • Retry update check"))
                .tooltip("Update check failed — click to retry")
                .on_click(move |_, _, cx| {
                    updater.update(cx, |u, cx| u.check(true, cx));
                })
                .into_any_element(),
            crate::updater::UpdateState::Idle => Button::new("status-check-updates")
                .cursor_pointer()
                .xsmall()
                .ghost()
                .icon(crate::icons::REFRESH)
                .label(format!("v{current} • Check for Updates"))
                .tooltip("Check GitHub Releases for a newer version")
                .on_click(move |_, _, cx| {
                    updater.update(cx, |u, cx| u.check(true, cx));
                })
                .into_any_element(),
        }
    }

    fn render_update_banner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(updater) = cx
            .try_global::<crate::updater::AppUpdater>()
            .map(|g| g.0.clone())
        else {
            return div().into_any_element();
        };
        let u = updater.read(cx);
        if !u.show_banner() {
            return div().into_any_element();
        }
        let theme = cx.theme();
        let current = rowlens_updater::current_version();

        match u.state().clone() {
            crate::updater::UpdateState::Available(rel) => {
                let ver = rel.version.clone();
                let html_url = rel.html_url.clone();
                let u_install = updater.clone();
                let u_skip = updater.clone();
                let u_dismiss = updater.clone();

                h_flex()
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .bg(theme.info.opacity(0.12))
                    .border_b_1()
                    .border_color(theme.border)
                    .items_center()
                    .child(
                        gpui_kit::component::Icon::new(crate::icons::DUMP)
                            .size_4()
                            .text_color(theme.info),
                    )
                    .child(div().text_sm().font_medium().child(format!(
                        "Rowlens v{} is available (current: v{}).",
                        rel.version, current
                    )))
                    .child(div().flex_1())
                    .when(!html_url.is_empty(), |row| {
                        let url = html_url.clone();
                        row.child(
                            Button::new("banner-release-notes")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label("Release Notes")
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    })
                    .child(
                        Button::new("banner-skip-version")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .label("Skip")
                            .on_click(move |_, _, cx| {
                                let v = ver.clone();
                                u_skip.update(cx, |u, cx| u.skip_version(v, cx));
                            }),
                    )
                    .child(
                        Button::new("banner-update-now")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::DUMP)
                            .label("Update & Restart")
                            .on_click(move |_, window, cx| {
                                crate::updater::request_install(&u_install, window, cx);
                            }),
                    )
                    .child(
                        Button::new("banner-dismiss")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Dismiss")
                            .on_click(move |_, _, cx| {
                                u_dismiss.update(cx, |u, cx| u.dismiss_banner(cx));
                            }),
                    )
                    .into_any_element()
            }
            crate::updater::UpdateState::Downloading {
                release,
                downloaded,
                total,
            } => {
                let progress = match total {
                    Some(t) if t > 0 => {
                        let pct = (downloaded.saturating_mul(100) / t).min(100);
                        format!(
                            "Downloading Rowlens v{}… {} / {} ({pct}%)",
                            release.version,
                            crate::updater::format_bytes(downloaded),
                            crate::updater::format_bytes(t),
                        )
                    }
                    _ => format!(
                        "Downloading Rowlens v{}… {}",
                        release.version,
                        crate::updater::format_bytes(downloaded)
                    ),
                };
                h_flex()
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .bg(theme.info.opacity(0.12))
                    .border_b_1()
                    .border_color(theme.border)
                    .items_center()
                    .child(Spinner::new().xsmall().color(theme.primary))
                    .child(div().text_sm().child(progress))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }
    fn render_empty_workspace(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .child(
                gpui_kit::component::Icon::new(crate::icons::CONSOLE)
                    .size_10()
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_base()
                    .font_semibold()
                    .text_color(theme.foreground)
                    .child("No consoles open"),
            )
            .child(
                div()
                    .max_w(px(360.))
                    .text_center()
                    .whitespace_normal()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(concat!(
                        "Open a new SQL console (",
                        crate::primary_label!("T"),
                        ") or select a table from the Explorer."
                    )),
            )
            .child(
                Button::new("empty-new-console")
                    .cursor_pointer()
                    .small()
                    .primary()
                    .icon(crate::icons::CONSOLE)
                    .label("New Console")
                    .on_click(cx.listener(|this, _, window, cx| this.new_console(window, cx))),
            )
            .into_any_element()
    }
}

type OpenTool = fn(&mut Workspace, &mut Window, &mut Context<Workspace>);

const DOCS_URL: &str = "https://tyha2404.github.io/rowlens/";
const ISSUES_URL: &str = "https://github.com/tyha2404/rowlens/issues";

/// The shortcut of `action` as the menus show it, empty when it has none.
fn shortcut_text(window: &Window, action: &dyn Action, cx: &App) -> String {
    window
        .bindings_for_action(action)
        .last()
        .map(|binding| {
            binding
                .keystrokes()
                .iter()
                .map(|k| k.display(cx.platform_info().os).to_string())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

/// Help → Check for Updates. The outcome shows in the status bar and, when a
/// release exists, in the update banner.
fn check_for_updates(window: &mut Window, cx: &mut App) {
    let Some(updater) = cx
        .try_global::<crate::updater::AppUpdater>()
        .map(|g| g.0.clone())
    else {
        return;
    };
    window.push_notification(Notification::info("Checking for updates…"), cx);
    updater.update(cx, |u, cx| u.check(true, cx));
}

/// Help → Show Log File: reveal `rowlens.log` in the file manager.
fn open_log_file(window: &mut Window, cx: &mut App) {
    match crate::log_file_path().filter(|p| p.exists()) {
        Some(path) => cx.reveal_path(&path),
        None => window.push_notification(Notification::warning("There is no log file yet."), cx),
    }
}

/// Handlers of the Tools menu items, one action per tool.
fn tool_actions(mut root: Stateful<Div>, cx: &mut Context<Workspace>) -> Stateful<Div> {
    macro_rules! tool {
        ($action:ty, $open:expr, $sql_only:expr) => {
            root = root.on_action(cx.listener(|this, _: &$action, window, cx| {
                this.run_menu_tool($open, $sql_only, window, cx)
            }));
        };
    }
    tool!(crate::OpenDashboard, Workspace::open_dashboard, true);
    tool!(crate::OpenSqlDiff, Workspace::open_sql_diff, true);
    tool!(crate::OpenSavedQueries, Workspace::open_bookmarks, false);
    tool!(
        crate::OpenSchemaCompare,
        Workspace::open_schema_compare,
        true
    );
    tool!(crate::OpenDataCompare, Workspace::open_data_compare, true);
    tool!(crate::OpenDataTransfer, Workspace::open_data_transfer, true);
    tool!(crate::OpenErDiagram, Workspace::tools_er_diagram, true);
    tool!(
        crate::OpenQueryBuilder,
        Workspace::tools_query_builder,
        true
    );
    tool!(crate::ImportData, Workspace::tools_import, true);
    tool!(crate::DumpDatabase, Workspace::tools_dump, true);
    tool!(crate::RestoreDatabase, Workspace::tools_restore, true);
    root
}

/// Entries of the toolbar's Tools menu. Database-scoped tools work on the
/// active console's database; the Explorer's right-click menu offers them
/// for any database, schema or table.
const TOOL_ENTRIES: &[(&str, IconName, OpenTool)] = &[
    (
        "Dashboard",
        crate::icons::DASHBOARD,
        Workspace::open_dashboard,
    ),
    ("SQL Diff", crate::icons::SQL_DIFF, Workspace::open_sql_diff),
    (
        "Saved queries",
        crate::icons::BOOKMARKS,
        Workspace::open_bookmarks,
    ),
    (
        "Schema Compare",
        crate::icons::COMPARE,
        Workspace::open_schema_compare,
    ),
    (
        "Data Compare",
        crate::icons::DATA_COMPARE,
        Workspace::open_data_compare,
    ),
    (
        "Data Transfer",
        crate::icons::TRANSFER,
        Workspace::open_data_transfer,
    ),
    (
        "ER Diagram",
        crate::icons::ER_DIAGRAM,
        Workspace::tools_er_diagram,
    ),
    (
        "Query Builder",
        crate::icons::QUERY_BUILDER,
        Workspace::tools_query_builder,
    ),
    (
        "Import Data…",
        crate::icons::IMPORT,
        Workspace::tools_import,
    ),
    ("Dump / Backup…", crate::icons::DUMP, Workspace::tools_dump),
    ("Restore…", crate::icons::RESTORE, Workspace::tools_restore),
];

/// Tools menu entries that act on the active console's database (the
/// explorer's right-click menu offers the same for any database).
impl Workspace {
    fn tools_database(&self, cx: &App) -> Option<String> {
        self.active_console()
            .and_then(|c| c.read(cx).effective_database(cx))
    }

    fn tools_er_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let database = self.tools_database(cx);
        self.open_diagram_for(database, window, cx);
    }

    fn tools_query_builder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::query_builder_view::open_query_builder(self, window, cx);
    }

    fn tools_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_import(window, cx);
    }

    fn tools_dump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let database = self.tools_database(cx);
        let request = crate::dump_view::DumpRequest {
            database,
            schema: None,
            tables: Vec::new(),
        };
        self.open_dump(request, window, cx);
    }

    fn tools_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let database = self.tools_database(cx);
        self.open_restore(crate::restore_view::RestoreRequest { database }, window, cx);
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_titlebar = !cfg!(target_os = "linux")
            || matches!(window.window_decorations(), Decorations::Client { .. });
        let menu_bar = self.menu_bar.clone();
        if self.shown_tool_is_ready() {
            cx.defer_in(window, |this, window, cx| this.fill_shown_tool(window, cx));
        }
        // The content fades in when the shown tab changes (the key is the tab).
        let content: AnyElement = match self.active_tool.and_then(|ix| self.tools.get(ix)) {
            Some(tool) => crate::motion::tab_enter(
                SharedString::from(format!("tab-tool-{}", tool.key)),
                div().size_full().child(match tool.view.clone() {
                    Some(view) => view.into_any_element(),
                    None => self.render_waiting_tool(tool, cx),
                }),
            )
            .into_any_element(),
            None => match self.active_console() {
                Some(console) => crate::motion::tab_enter(
                    SharedString::from(format!("tab-console-{}", console.entity_id())),
                    div().size_full().child(AnyView::from(console.clone())),
                )
                .into_any_element(),
                None => self.render_empty_workspace(cx),
            },
        };
        v_flex()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &RunStatement, window, cx| {
                if let Some(c) = this.active_console().cloned() {
                    c.update(cx, |c, cx| c.run_statement(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &RunScript, window, cx| {
                if let Some(c) = this.active_console().cloned() {
                    c.update(cx, |c, cx| c.run_script(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &CancelQuery, _, cx| {
                if let Some(c) = this.active_console().cloned() {
                    c.update(cx, |c, cx| c.cancel(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &CommitTransaction, window, cx| {
                if let Some(c) = this.shown_console().cloned() {
                    c.update(cx, |c, cx| c.end_transaction_by_key(true, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &RollbackTransaction, window, cx| {
                if let Some(c) = this.shown_console().cloned() {
                    c.update(cx, |c, cx| c.end_transaction_by_key(false, window, cx));
                }
            }))
            // Only reached from the menu or the palette, when no text field has
            // the focus: the shortcuts act on the focused field itself.
            .on_action(cx.listener(|this, _: &Undo, window, cx| {
                if let Some(c) = this.shown_console().cloned() {
                    c.update(cx, |c, cx| c.dispatch_to_editor(Box::new(Undo), window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &Redo, window, cx| {
                if let Some(c) = this.shown_console().cloned() {
                    c.update(cx, |c, cx| c.dispatch_to_editor(Box::new(Redo), window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FocusExplorerSearch, window, cx| {
                this.explorer
                    .update(cx, |explorer, cx| explorer.focus_search(window, cx))
            }))
            .on_action(cx.listener(|this, _: &NewConsole, window, cx| this.new_console(window, cx)))
            .on_action(
                cx.listener(|this, _: &ShowHistory, window, cx| this.open_history(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                if this.confirm_quit(window, cx) {
                    cx.quit();
                }
            }))
            .on_action(cx.listener(
                |this, _: &CloseConsole, window, cx| match this.active_tool {
                    Some(ix) => this.close_tool(ix, window, cx),
                    None => this.close_console(this.active, window, cx),
                },
            ))
            .on_action(cx.listener(|this, _: &MoveTabLeft, _, cx| this.move_active_tab(false, cx)))
            .on_action(cx.listener(|this, _: &MoveTabRight, _, cx| this.move_active_tab(true, cx)))
            .on_action(cx.listener(|this, _: &FormatSql, window, cx| {
                if let Some(c) = this.active_console().cloned() {
                    c.update(cx, |c, cx| c.format_sql(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &RenameSymbol, window, cx| {
                if let Some(c) = this.active_console().cloned() {
                    c.update(cx, |c, cx| c.rename_symbol(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &AskAi, window, cx| this.open_ai(window, cx)))
            .on_action(cx.listener(|this, _: &OpenConnections, window, cx| {
                this.open_connections(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ImportConnections, window, cx| {
                this.open_import_connections(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleAiPanel, window, cx| this.toggle_ai_panel(window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                this.open_command_palette(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &OpenQuickOpen, window, cx| this.open_quick_open(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowAbout, window, cx| this.show_about(window, cx)))
            .on_action(
                cx.listener(|_, _: &CheckForUpdates, window, cx| check_for_updates(window, cx)),
            )
            .on_action(|_: &OpenDocs, _, cx| cx.open_url(DOCS_URL))
            .on_action(|_: &ReportIssue, _, cx| cx.open_url(ISSUES_URL))
            .on_action(cx.listener(|_, _: &OpenLogFile, window, cx| open_log_file(window, cx)))
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_action(|_: &MinimizeWindow, window, _| window.minimize_window())
            .on_action(|_: &ZoomWindow, window, _| window.zoom_window())
            .on_action(
                cx.listener(|this, _: &AddBookmark, window, cx| this.add_bookmark(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ExplainAnalyze, window, cx| {
                if let Some(c) = this.active_console().cloned() {
                    c.update(cx, |c, cx| c.explain_analyze(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ExplainQuery, window, cx| {
                if let Some(c) = this.active_console().cloned() {
                    c.update(cx, |c, cx| c.explain_statement(window, cx));
                }
            }))
            .map(|root| tool_actions(root, cx))
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .when(show_titlebar, |this| {
                // The title bar carries no text: the window title is the
                // system's to show. Without a native menu bar the menus sit
                // at its start.
                this.child(
                    TitleBar::new()
                        .on_close_window(|_, _, cx| cx.quit())
                        .children(menu_bar.clone().map(|bar| div().child(bar))),
                )
            })
            // Server-side decorations (X11) leave no title bar to draw into:
            // the menus get a row of their own.
            .when(!show_titlebar, |this| {
                this.children(menu_bar.map(|bar| {
                    h_flex()
                        .w_full()
                        .px_1()
                        .py_0p5()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(bar)
                }))
            })
            .child(self.render_toolbar(cx))
            .child(self.render_update_banner(cx))
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("main")
                        .child(
                            resizable_panel()
                                .size(px(260.))
                                .size_range(px(160.)..px(600.))
                                .child(self.explorer.clone()),
                        )
                        .child(
                            resizable_panel().child(
                                v_flex()
                                    .size_full()
                                    .child(self.render_tabs(cx))
                                    .child(div().flex_1().min_h_0().child(content)),
                            ),
                        )
                        .when(self.ai_open, |this| {
                            this.child(
                                resizable_panel()
                                    .size(px(360.))
                                    .size_range(px(280.)..px(720.))
                                    .child(self.ai.clone()),
                            )
                        }),
                ),
            )
            .child(self.render_status_bar(cx))
    }
}

fn snapshot_slot(slot: &ConnectionSlot, adhoc: bool) -> ExplorerSlot {
    let state = match &slot.state {
        SourceState::Disconnected => ExplorerSlotState::Disconnected,
        SourceState::Connecting(_) => ExplorerSlotState::Connecting,
        SourceState::Connected { version, .. } => ExplorerSlotState::Connected {
            version: version.clone(),
        },
        SourceState::Failed(e) => ExplorerSlotState::Failed(e.clone()),
    };
    // The safety marks tell what the open session does, not what was saved
    // since: a connection must never look read-only while it accepts writes.
    let mut config = slot.config.clone();
    if let Some(live) = slot.source() {
        config.read_only = live.read_only;
        config.environment = live.environment;
    }
    ExplorerSlot {
        id: slot.id.clone(),
        config,
        state,
        databases: slot.databases.clone(),
        adhoc,
    }
}

/// A database name short enough to show in the status bar or to type: a
/// SQLite database is a file path, so only its file name is kept.
pub(crate) fn short_database_name(db: &str) -> String {
    if db.contains(['/', '\\'])
        && let Some(name) = std::path::Path::new(db).file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    db.to_owned()
}

/// The key of a tool tab: the same tool opens once per connection.
fn tool_key(conn_id: Option<&str>, key: &str) -> String {
    match conn_id {
        Some(id) => format!("{id}:{key}"),
        None => key.to_owned(),
    }
}

/// Kinds of [`SavedTool`] that `Workspace::reopen_tool` knows.
fn can_reopen(kind: &str) -> bool {
    [
        "bookmarks",
        "sql-diff",
        "er-diagram",
        "dashboard",
        "import",
        "data-transfer",
        "schema-compare",
        "data-compare",
        "query-builder",
        "restore",
        "dump",
        "export",
        "designer",
        "ddl",
    ]
    .contains(&kind)
}

/// The identity `config` would have if it were opened from a URL, unsaved.
/// The identity `config` would have if it were opened from a URL, unsaved.
fn adhoc_identity(config: &ConnectionConfig) -> String {
    ConnectionConfig {
        id: String::new(),
        ..config.clone()
    }
    .identity()
}

#[cfg(test)]
mod short_name_tests {
    use super::short_database_name;

    #[test]
    fn sqlite_paths_show_only_the_file_name() {
        assert_eq!(
            short_database_name("/tmp/data/analytics.db"),
            "analytics.db"
        );
        assert_eq!(short_database_name("shop"), "shop");
        assert_eq!(short_database_name("main"), "main");
    }
}

#[cfg(test)]
mod ellipsize_tests {
    use super::ellipsize;

    #[test]
    fn short_text_is_kept_and_long_text_gets_an_ellipsis() {
        assert_eq!(ellipsize("orders", 10), "orders");
        assert_eq!(ellipsize("abcdefghij", 10), "abcdefghij");
        assert_eq!(ellipsize("abcdefghijk", 10), "abcdefghi…");
        // Counted in characters, not bytes.
        assert_eq!(ellipsize("đơn hàng khách", 6), "đơn h…");
    }
}

/// The menu bar's actions reach the workspace: each item has a handler where
/// focus is, and the ones with visible effects do their job.
#[cfg(test)]
mod menu_action_tests {
    use gpui_kit::component::{Root, WindowExt as _};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Entity, TestAppContext, WindowHandle, WindowOptions, px, size,
    };

    use super::Workspace;

    fn open(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<Workspace>) {
        // The workspace reads and writes its config on start.
        crate::test_support::isolate_config_dir();
        // The panels start work on the app's own Tokio runtime (key checks,
        // metadata): let the test scheduler tolerate those threads.
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: Default::default(),
                    size: size(px(1100.), px(700.)),
                })),
                ..Default::default()
            };
            let (window, view) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Workspace::new(window, cx))
            })
            .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        })
    }

    #[gpui_kit::test]
    fn every_menu_command_has_a_handler_in_the_workspace(cx: &mut TestAppContext) {
        let (handle, ws) = open(cx);
        cx.update_window(handle.into(), |_, window, cx| {
            let focus = ws.read(cx).focus.clone();
            focus.focus(window, cx);
            window.render_frame(cx);
            for macos in [true, false] {
                for (label, menu, action) in crate::menus::command_entries(macos) {
                    // Grid commands act on the focused results grid; Hide and
                    // Hide Others are app-wide handlers set up in `main`.
                    let elsewhere = ["Copy", "Paste Rows", "Edit Cell", "Submit Edits"]
                        .contains(&label.as_str())
                        || label.starts_with("Hide");
                    if elsewhere {
                        continue;
                    }
                    assert!(
                        window.is_action_available(action.as_ref(), cx),
                        "{menu} › {label} has no handler in the workspace"
                    );
                }
            }
        })
        .unwrap();
    }

    /// Dispatch `action` from the workspace and let the app process it
    /// (dispatching is deferred to the end of the current effect cycle).
    fn dispatch(
        cx: &mut TestAppContext,
        handle: WindowHandle<Root>,
        action: impl gpui_kit::Action,
    ) {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_action(Box::new(action), cx)
        })
        .unwrap();
        cx.run_until_parked();
        for _ in 0..2 {
            cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn view_menu_actions_do_their_job(cx: &mut TestAppContext) {
        let (handle, ws) = open(cx);
        cx.update_window(handle.into(), |_, window, cx| {
            let focus = ws.read(cx).focus.clone();
            focus.focus(window, cx);
            window.render_frame(cx);
            assert!(!ws.read(cx).ai_open);
        })
        .unwrap();

        dispatch(cx, handle, crate::ToggleAiPanel);
        assert!(
            cx.read_entity(&ws, |ws, _| ws.ai_open),
            "Toggle AI Panel opens the panel"
        );
        dispatch(cx, handle, crate::ToggleAiPanel);
        assert!(
            !cx.read_entity(&ws, |ws, _| ws.ai_open),
            "and closes it again"
        );

        cx.update_window(handle.into(), |_, window, cx| {
            // Closing the panel must leave the shortcuts working.
            assert!(!window.has_active_dialog(cx));
        })
        .unwrap();
        dispatch(cx, handle, crate::OpenCommandPalette);
        cx.update_window(handle.into(), |_, window, cx| {
            assert!(
                window.has_active_dialog(cx),
                "the palette opens as a dialog"
            );
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn tabs_are_reordered_by_dragging_and_by_keyboard(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let (handle, ws) = open(cx);
        cx.update_window(handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.consoles.clear();
                ws.tab_order = Default::default();
                for title in ["a", "b", "c"] {
                    ws.add_console(Some(title.into()), "", None, window, cx);
                }
                ws.activate(1, cx);
            });
            let focus = ws.read(cx).focus.clone();
            focus.focus(window, cx);
            window.render_frame(cx);
        })
        .unwrap();
        // The tabs in order, with the shown one last.
        let state = |cx: &mut TestAppContext| {
            cx.read_entity(&ws, |ws, cx| {
                let saved = ws.saved_consoles(cx);
                let titles: Vec<_> = saved.consoles.iter().map(|c| c.title.clone()).collect();
                format!("{} {}", titles.concat(), titles[saved.active])
            })
        };
        // On the title of tab `ix`: just left of its close button.
        let title_at = |window: &gpui_kit::Window, ix: usize| {
            let close = window.find(("close-console", ix)).bounds();
            gpui_kit::point(close.left() - px(20.), close.center().y)
        };
        let drag = |cx: &mut TestAppContext, from: usize, to: usize| {
            cx.update_window(handle.into(), |_, window, cx| {
                let (from, to) = (title_at(window, from), title_at(window, to));
                window.drag(from, to, cx);
                window.render_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        assert_eq!(state(cx), "abc b");
        drag(cx, 0, 2);
        assert_eq!(state(cx), "bca b", "to the right, the shown tab stays");
        drag(cx, 2, 0);
        assert_eq!(state(cx), "abc b", "and back to the left");

        // Dropped on the empty strip after the last tab.
        cx.update_window(handle.into(), |_, window, cx| {
            let from = title_at(window, 0);
            let to = title_at(window, 2) + gpui_kit::point(px(100.), px(0.));
            window.drag(from, to, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(state(cx), "bca b", "to the end");

        dispatch(cx, handle, crate::MoveTabRight);
        assert_eq!(state(cx), "cba b");
        for _ in 0..3 {
            dispatch(cx, handle, crate::MoveTabRight);
        }
        assert_eq!(state(cx), "cab b", "stops at the end");
        dispatch(cx, handle, crate::MoveTabLeft);
        assert_eq!(state(cx), "cba b");
    }

    /// Titles of every tab from left to right as drawn, the shown one in brackets.
    fn strip(
        cx: &mut TestAppContext,
        handle: WindowHandle<Root>,
        ws: &Entity<Workspace>,
    ) -> String {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let ws = ws.read(cx);
            let mut tabs = Vec::new();
            for (ix, c) in ws.consoles.iter().enumerate() {
                let shown = ws.active_tool.is_none() && ws.active == ix;
                let left = window.find(("console-tab", ix)).bounds().left();
                tabs.push((left, c.read(cx).title.clone(), shown));
            }
            for (ix, t) in ws.tools.iter().enumerate() {
                let left = window.find(("tool-tab", ix)).bounds().left();
                tabs.push((left, t.title.clone(), ws.active_tool == Some(ix)));
            }
            tabs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            tabs.iter()
                .map(|(_, title, shown)| match shown {
                    true => format!("[{title}]"),
                    false => title.to_string(),
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap()
    }

    fn open_mixed_tabs(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<Workspace>) {
        let (handle, ws) = open(cx);
        cx.update_window(handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| {
                // The welcome console is the first tab.
                ws.consoles[0].update(cx, |c, _| c.title = "a".into());
                ws.open_bookmarks(window, cx);
                ws.add_console(Some("b".into()), "", None, window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        (handle, ws)
    }

    #[gpui_kit::test]
    fn a_new_tab_opens_last_and_any_tab_can_be_dragged(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let (handle, ws) = open_mixed_tabs(cx);
        assert_eq!(strip(cx, handle, &ws), "a Saved queries [b]");

        let drag = |cx: &mut TestAppContext, from: &'static str, to: &'static str, ix: usize| {
            cx.update_window(handle.into(), |_, window, cx| {
                let at = |id: &'static str, ix: usize| {
                    let close = window.find((id, ix)).bounds();
                    gpui_kit::point(close.left() - px(20.), close.center().y)
                };
                let (from, to) = (at(from, 0), at(to, ix));
                window.drag(from, to, cx);
                window.render_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        // A console over a tool, then the tool past the last console.
        drag(cx, "close-console", "close-tool", 0);
        assert_eq!(strip(cx, handle, &ws), "Saved queries a [b]");
        drag(cx, "close-tool", "close-console", 1);
        assert_eq!(strip(cx, handle, &ws), "a [b] Saved queries");

        cx.update_window(handle.into(), |_, window, cx| {
            ws.read(cx).focus.clone().focus(window, cx);
            window.render_frame(cx);
        })
        .unwrap();
        dispatch(cx, handle, crate::MoveTabRight);
        assert_eq!(strip(cx, handle, &ws), "a Saved queries [b]");
        dispatch(cx, handle, crate::MoveTabLeft);
        dispatch(cx, handle, crate::MoveTabLeft);
        assert_eq!(strip(cx, handle, &ws), "[b] a Saved queries");
    }

    #[gpui_kit::test]
    fn holding_a_dragged_tab_at_the_edge_scrolls_the_strip(cx: &mut TestAppContext) {
        use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
        let _serial = crate::test_support::serial();
        let (handle, ws) = open(cx);
        cx.update_window(handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| {
                for n in 0..40 {
                    ws.add_console(Some(format!("console {n}")), "", None, window, cx);
                }
            });
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        let offset = |cx: &mut TestAppContext| {
            cx.read_entity(&ws, |ws, _| f32::from(ws.tab_scroll.offset().x))
        };
        let hold = |cx: &mut TestAppContext| {
            for _ in 0..10 {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(20));
                cx.run_until_parked();
                cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
                    .unwrap();
            }
        };
        let start = offset(cx);
        assert!(
            start < -200.,
            "the last tab is shown, so the strip is scrolled"
        );
        let edge = cx
            .update_window(handle.into(), |_, window, cx| {
                let close = window.find(("close-console", 40usize)).bounds();
                let from = gpui_kit::point(close.left() - px(20.), close.center().y);
                let strip = ws.read(cx).tab_scroll.bounds();
                let edge = gpui_kit::point(strip.left() + px(6.), from.y);
                let button = MouseButton::Left;
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button,
                        position: from,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                for position in [from - gpui_kit::point(px(20.), px(0.)), edge, edge] {
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position,
                            pressed_button: Some(button),
                            ..Default::default()
                        }),
                        cx,
                    );
                    window.render_frame(cx);
                }
                assert!(cx.has_active_drag());
                edge
            })
            .unwrap();
        hold(cx);
        let scrolled = offset(cx);
        assert!(scrolled > start + 50., "{start} -> {scrolled}");

        // Dropped: it stops.
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: edge,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.render_frame(cx);
        })
        .unwrap();
        let dropped = offset(cx);
        hold(cx);
        assert_eq!(offset(cx), dropped);
    }

    #[gpui_kit::test]
    fn closing_a_tab_shows_its_neighbour_or_keeps_the_shown_one(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let (handle, ws) = open_mixed_tabs(cx);
        // Closing a tab in the background leaves the shown one alone.
        cx.update_window(handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| {
                ws.activate_tool(0, cx);
                ws.close_console(0, window, cx);
            })
        })
        .unwrap();
        assert_eq!(strip(cx, handle, &ws), "[Saved queries] b");

        // Closing the shown one, by the shortcut from the editor: the tab on
        // its left is next, and the shortcut keeps working after it.
        cx.update_window(handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| ws.activate(0, cx));
            window.render_frame(cx);
            let console = ws.read(cx).consoles[0].clone();
            console.update(cx, |c, cx| c.focus_editor(window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        dispatch(cx, handle, crate::CloseConsole);
        assert_eq!(strip(cx, handle, &ws), "[Saved queries]");
        dispatch(cx, handle, crate::CloseConsole);
        assert_eq!(strip(cx, handle, &ws), "");
    }
}

/// What the workspace asks before work or data is lost, on a real SQLite file.
#[cfg(test)]
mod safety_tests {
    use std::time::{Duration, Instant};

    use gpui_kit::component::{Root, WindowExt as _};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Context, Entity, TestAppContext, Window, WindowHandle};
    use rowlens_core::ConnectionConfig;

    use super::Workspace;
    use crate::objects::{ObjectAction, ObjectKind, ObjectRef};

    struct Bench {
        window: WindowHandle<Root>,
        ws: Entity<Workspace>,
        slot: String,
        config: ConnectionConfig,
        _dir: tempfile::TempDir,
    }

    /// A workspace connected to a database with table `t` (one row, `a`).
    fn open(cx: &mut TestAppContext, read_only: bool) -> Bench {
        crate::test_support::isolate_config_dir();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", dir.path().join("w.db").display());
        let config = ConnectionConfig::from_url(&url).unwrap();
        run(
            &config,
            "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT)",
        );
        run(&config, "INSERT INTO t VALUES (1, 'a')");
        let (window, ws) = cx.update(|cx| {
            let (window, view) = gpui_kit::open_window(Default::default(), cx, |window, cx| {
                cx.new(|cx| Workspace::new(window, cx))
            })
            .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        });
        let mut live = config.clone();
        live.read_only = read_only;
        let bench = Bench {
            window,
            ws,
            slot: super::slot_id(&live),
            config,
            _dir: dir,
        };
        bench.update(cx, |ws, window, cx| {
            ws.consoles.clear();
            ws.tab_order = Default::default();
            ws.connect_with(live, window, cx);
        });
        bench.wait(cx, "the connection", |ws, _| ws.tool_context().is_some());
        bench
    }

    /// The first cell `sql` returns, in a session of its own.
    fn run(config: &ConnectionConfig, sql: &str) -> Option<String> {
        let (config, sql) = (config.clone(), sql.to_owned());
        futures::executor::block_on(crate::runtime::run(async move {
            let conn = rowlens_drivers::connect(&config, None).await?;
            crate::data_tools::query(&*conn, &sql).await
        }))
        .expect("sql")
        .first()
        .map(|r| r[0].display().into_owned())
    }

    impl Bench {
        fn update(
            &self,
            cx: &mut TestAppContext,
            f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
        ) {
            cx.update_window(self.window.into(), |_, window, cx| {
                self.ws.update(cx, |ws, cx| f(ws, window, cx))
            })
            .unwrap();
            self.frame(cx);
        }

        fn frame(&self, cx: &mut TestAppContext) {
            cx.run_until_parked();
            cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
        }

        fn wait(
            &self,
            cx: &mut TestAppContext,
            what: &str,
            done: impl Fn(&Workspace, &gpui_kit::App) -> bool,
        ) {
            let start = Instant::now();
            loop {
                self.frame(cx);
                if cx.read_entity(&self.ws, |ws, cx| done(ws, cx)) {
                    return;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "timed out: {what}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn asks(&self, cx: &mut TestAppContext) -> bool {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.has_active_dialog(cx)
            })
            .unwrap()
        }

        /// Press `button` of the open question.
        fn answer(&self, cx: &mut TestAppContext, button: &'static str) {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.within("dialog").click(button, cx)
            })
            .unwrap();
            self.frame(cx);
        }

        fn type_text(&self, cx: &mut TestAppContext, text: &str) {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.input(text, cx);
                window.press("enter", cx);
            })
            .unwrap();
            self.frame(cx);
        }

        fn drop_table(&self, cx: &mut TestAppContext) {
            let table = ObjectRef {
                database: None,
                schema: "main".into(),
                kind: ObjectKind::Table,
                name: "t".into(),
                extra: None,
            };
            self.update(cx, |ws, window, cx| {
                crate::objects::handle(ws, ObjectAction::Drop(table), window, cx)
            });
        }

        fn tables(&self) -> Option<String> {
            run(
                &self.config,
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 't'",
            )
        }

        /// A console with an uncommitted UPDATE.
        fn open_transaction(&self, cx: &mut TestAppContext) {
            self.update(cx, |ws, window, cx| {
                ws.add_console(Some("work".into()), "", None, window, cx);
                let console = ws.consoles.last().unwrap().clone();
                console.update(cx, |c, cx| {
                    c.set_tx_mode(crate::console::TxMode::Manual, cx);
                    c.run_sql("UPDATE t SET name = 'b' WHERE id = 1".into(), window, cx);
                });
            });
            self.wait(cx, "the UPDATE", |ws, cx| {
                let c = ws.consoles.last().unwrap().read(cx);
                c.in_transaction() && !c.is_running()
            });
        }

        fn name(&self) -> Option<String> {
            run(&self.config, "SELECT name FROM t")
        }
    }

    /// CON-21: tool tabs come back in their place, and wait for their connection.
    #[gpui_kit::test]
    fn tool_tabs_come_back_after_a_restart(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let bench = open(cx, false);
        let mut config = bench.config.clone();
        config.name = "restart".into();
        let id = cx.update(|cx| {
            let connections = bench.ws.read(cx).connections.clone();
            connections
                .update(cx, |c, cx| c.save(config, cx))
                .expect("saved")
        });
        bench.update(cx, |ws, window, cx| ws.connect_by_id(&id, window, cx));
        bench.wait(cx, "the saved connection", |ws, _| {
            ws.slots[&id].is_connected()
        });
        bench.update(cx, |ws, window, cx| {
            ws.active_conn = Some(id.clone());
            ws.open_dashboard(window, cx);
            ws.add_console(Some("last".into()), "", None, window, cx);
            ws.open_bookmarks(window, cx);
            // A new table has nothing to come back to.
            ws.active_conn = Some(id.clone());
            crate::table_designer::open_designer(ws, None, "main".into(), None, window, cx);
            let dashboard = ws.tools.iter().position(|t| t.title == "Dashboard");
            ws.activate_tool(dashboard.unwrap(), cx);
        });
        let titles = |ws: &Workspace, cx: &gpui_kit::App| -> Vec<String> {
            ws.tab_order
                .iter()
                .map(|tab| match tab {
                    super::TabKey::Console(id) => ws.consoles[ws.console_ix(*id).unwrap()]
                        .read(cx)
                        .title
                        .to_string(),
                    super::TabKey::Tool(key) => ws
                        .tools
                        .iter()
                        .find(|t| t.key == *key)
                        .unwrap()
                        .title
                        .to_string(),
                })
                .collect()
        };
        let before = cx.read_entity(&bench.ws, titles);
        assert_eq!(
            before[before.len() - 4..],
            ["Dashboard", "last", "Saved queries", "New table"]
        );

        // Through the file, as a restart does.
        let path = bench._dir.path().join("consoles.toml");
        let saved = cx.read_entity(&bench.ws, |ws, cx| ws.saved_consoles(cx));
        saved.save(&path).unwrap();
        let saved = rowlens_config::SavedConsoles::load(&path);
        let (window, ws) = cx.update(|cx| {
            let (window, view) = gpui_kit::open_window(Default::default(), cx, |window, cx| {
                cx.new(|cx| Workspace::new(window, cx))
            })
            .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        });
        let next = Bench {
            window,
            ws,
            slot: id.clone(),
            config: bench.config.clone(),
            _dir: tempfile::tempdir().unwrap(),
        };
        next.update(cx, |ws, window, cx| {
            ws.consoles.clear();
            ws.tab_order = Default::default();
            ws.restore_tabs(&saved, window, cx);
        });
        assert_eq!(
            cx.read_entity(&next.ws, titles),
            before[..before.len() - 1],
            "in the same order"
        );
        let shown = cx.read_entity(&next.ws, |ws, _| {
            ws.active_tool.map(|ix| ws.tools[ix].title.to_string())
        });
        assert_eq!(shown.as_deref(), Some("Dashboard"), "the shown tab too");

        // It connects from the tab itself, then shows the tool.
        let find = |cx: &mut TestAppContext, name: &'static str| {
            cx.update_window(next.window.into(), |_, window, _| {
                window.try_find(name).is_some()
            })
            .unwrap()
        };
        assert!(find(cx, "tool-waiting"));
        cx.update_window(next.window.into(), |_, window, cx| {
            window.click("tool-connect", cx)
        })
        .unwrap();
        next.wait(cx, "the connection", |ws, _| ws.slots[&id].is_connected());
        next.frame(cx);
        assert!(!find(cx, "tool-waiting"));
        assert_eq!(cx.read_entity(&next.ws, titles), before[..before.len() - 1]);

        cx.update(|cx| {
            let connections = next.ws.read(cx).connections.clone();
            connections.update(cx, |c, cx| c.remove(&id, cx)).ok();
        });
    }

    /// CON-25: every kind of tool opens again as the same tab.
    #[gpui_kit::test]
    fn every_kind_of_tool_can_be_reopened(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let bench = open(cx, false);
        let db = || Some("main".to_owned());
        bench.update(cx, |ws, window, cx| {
            ws.open_bookmarks(window, cx);
            ws.open_sql_diff(window, cx);
            ws.open_diagram_for(None, window, cx);
            ws.open_dashboard(window, cx);
            ws.open_import(window, cx);
            ws.open_data_transfer(window, cx);
            ws.open_schema_compare(window, cx);
            ws.open_data_compare(window, cx);
            crate::query_builder_view::open_query_builder(ws, window, cx);
            ws.open_restore(super::RestoreRequest { database: None }, window, cx);
            let dump = super::DumpRequest {
                database: None,
                schema: db(),
                tables: vec!["t".into()],
            };
            ws.open_dump(dump, window, cx);
            ws.open_export("SELECT 1".into(), None, Some("t".into()), window, cx);
            let (schema, table) = ("main".to_owned(), Some("t".to_owned()));
            crate::table_designer::open_designer(ws, None, schema, table, window, cx);
            let table = ObjectRef {
                database: None,
                schema: "main".into(),
                kind: ObjectKind::Table,
                name: "t".into(),
                extra: None,
            };
            crate::ddl_viewer::open_object_ddl(ws, table, window, cx);
        });
        let keys = |ws: &Workspace| ws.tools.iter().map(|t| t.key.clone()).collect::<Vec<_>>();
        let before = cx.read_entity(&bench.ws, |ws, _| keys(ws));
        assert_eq!(before.len(), 14);

        // As restored: the same tabs, not built yet.
        bench.update(cx, |ws, _, _| {
            for tool in &mut ws.tools {
                assert!(super::can_reopen(&tool.saved.kind), "{}", tool.saved.kind);
                tool.view = None;
            }
        });
        for ix in 0..before.len() {
            bench.update(cx, |ws, _, cx| ws.activate_tool(ix, cx));
            bench.frame(cx);
        }
        cx.read_entity(&bench.ws, |ws, _| {
            assert_eq!(keys(ws), before);
            for tool in &ws.tools {
                assert!(tool.view.is_some(), "{} was not opened", tool.key);
            }
        });
    }

    /// EXP-08: Drop needs the table's name, on any connection.
    #[gpui_kit::test]
    fn dropping_a_table_needs_its_name_typed(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let bench = open(cx, false);
        bench.drop_table(cx);
        assert!(bench.asks(cx));
        bench.type_text(cx, "x");
        assert!(bench.asks(cx), "a wrong name keeps the question open");
        assert_eq!(bench.tables().as_deref(), Some("1"));

        bench.answer(cx, "typed-cancel");
        bench.drop_table(cx);
        bench.type_text(cx, "t");
        bench.wait(cx, "the DROP", |_, _| {
            bench.tables().as_deref() == Some("0")
        });
    }

    /// EXP-08, SAFE-05: nothing is dropped on a read-only connection.
    #[gpui_kit::test]
    fn a_read_only_connection_drops_nothing(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let bench = open(cx, true);
        bench.drop_table(cx);
        assert!(!bench.asks(cx));
        assert_eq!(bench.tables().as_deref(), Some("1"));
    }

    /// CON-23: closing a tab with an open transaction asks, then rolls back.
    #[gpui_kit::test]
    fn closing_a_tab_with_a_transaction_is_confirmed(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let bench = open(cx, false);
        bench.open_transaction(cx);
        let tabs = cx.read_entity(&bench.ws, |ws, _| ws.consoles.len());
        let close = |cx: &mut TestAppContext| {
            bench.update(cx, |ws, window, cx| ws.close_console(tabs - 1, window, cx))
        };
        close(cx);
        assert!(bench.asks(cx));
        bench.answer(cx, "cancel");
        cx.read_entity(&bench.ws, |ws, cx| {
            assert_eq!(ws.consoles.len(), tabs);
            assert!(ws.consoles[tabs - 1].read(cx).in_transaction());
        });

        close(cx);
        bench.answer(cx, "ok");
        bench.wait(cx, "the tab to close", |ws, cx| {
            ws.open_transactions(&bench.slot, cx).is_empty()
        });
        assert_eq!(bench.name().as_deref(), Some("a"));
    }

    /// CONN-12: so does disconnecting.
    #[gpui_kit::test]
    fn disconnecting_with_a_transaction_is_confirmed(cx: &mut TestAppContext) {
        let _serial = crate::test_support::serial();
        let bench = open(cx, false);
        bench.open_transaction(cx);
        let slot = bench.slot.clone();
        bench.update(cx, |ws, window, cx| ws.disconnect_slot(&slot, window, cx));
        assert!(bench.asks(cx));
        bench.answer(cx, "cancel");
        assert!(cx.read_entity(&bench.ws, |ws, _| ws.tool_context().is_some()));

        bench.update(cx, |ws, window, cx| ws.disconnect_slot(&slot, window, cx));
        bench.answer(cx, "ok");
        bench.wait(cx, "the disconnect", |ws, _| ws.tool_context().is_none());
        assert_eq!(bench.name().as_deref(), Some("a"));
    }
}
