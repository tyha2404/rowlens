//! AI Assistant: a chat panel docked on the right of the workspace.
//!
//! The assistant always talks about one database: the one the active
//! console works in (the one focused in the explorer). Each database has
//! its own conversation, so follow-up questions keep their context and
//! switching database switches conversation. Before a question is sent the
//! schemas of that database are loaded; only metadata (tables, columns,
//! keys) and the console's statement are sent, never query results, and
//! the tables most relevant to the conversation are picked when the
//! database is large.
//!
//! Answers stream in. Generated SQL is shown with its safety check and only
//! is only offered with a Copy button: the user pastes it into a console
//! and runs it there.

use crate::pointer::PointerExt as _;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::channel::mpsc;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, SelectState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_ai::{AiConfig, AiContext, AiError, AiProvider, Answer, Exchange, Task as AiTask};
use rowlens_config::{
    AiChatStore, AiProviderChoice, SavedChat, SavedTurn, new_id, shared_secret_store,
};
use rowlens_core::{DriverKind, Environment, Error};
use rowlens_sql::{AiForeignKey, AiSqlValidation, AiTableDetail, Catalog, Dialect, SchemaContext};

use crate::connection_manager::Choice;
use crate::console::ConsoleTab;
use crate::explorer::is_system_schema;
use crate::metadata::MetaStatus;
use crate::settings::settings;
use crate::tools::ToolContext;

/// Tables sent with a question at most.
const MAX_CONTEXT_TABLES: usize = 300;
/// Size of the schema text sent with a question (about 7k tokens).
const MAX_CONTEXT_CHARS: usize = 30_000;
/// How long a question waits for comments, indexes and CHECK rules once the
/// columns are known (they are optional).
const DETAIL_WAIT: Duration = Duration::from_secs(6);
/// How long a question waits for the database's schemas to load.
const SCHEMA_WAIT: Duration = Duration::from_secs(15);
/// Schemas whose details (comments, indexes, CHECK rules) a question loads
/// at most: each one is a full introspection on the server.
const MAX_DETAIL_SCHEMAS: usize = 4;
/// Earlier text that steers the choice of tables (question and SQL of the
/// last turns).
const HINT_TURNS: usize = 3;

pub fn provider_from_choice(choice: AiProviderChoice) -> AiProvider {
    match choice {
        AiProviderChoice::Anthropic => AiProvider::Anthropic,
        AiProviderChoice::Google => AiProvider::Google,
        AiProviderChoice::Openai => AiProvider::OpenAi,
        AiProviderChoice::Local => AiProvider::Local,
    }
}

/// The API key for `provider`: the secret store first, then provider env vars. Blocking.
pub fn stored_key(provider: AiProvider) -> Option<String> {
    shared_secret_store()
        .get(provider.keychain_id())
        .ok()
        .flatten()
        .or_else(|| {
            provider
                .env_vars()
                .iter()
                .find_map(|var| std::env::var(var).ok())
        })
        .filter(|k| !k.trim().is_empty())
}

/// The environment variable `stored_key` would fall back to, when no key is
/// saved for `provider` and one of its variables is set. Blocking.
pub fn key_from_env(provider: AiProvider) -> Option<&'static str> {
    let saved = shared_secret_store()
        .get(provider.keychain_id())
        .ok()
        .flatten()
        .is_some_and(|k| !k.trim().is_empty());
    if saved {
        return None;
    }
    provider
        .env_vars()
        .iter()
        .copied()
        .find(|var| std::env::var(var).is_ok_and(|v| !v.trim().is_empty()))
}

/// Save the key for `provider` (empty: delete it). Blocking.
pub fn store_key(provider: AiProvider, key: &str) -> Result<(), String> {
    let store = shared_secret_store();
    let id = provider.keychain_id();
    if key.is_empty() {
        store.delete(id)
    } else {
        store.set(id, key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiMode {
    Generate,
    Explain,
    Fix,
    Optimize,
    ReviewSafety,
    ToPostgres,
    ToMySql,
    ToSqlite,
}

impl AiMode {
    const ALL: [AiMode; 8] = [
        AiMode::Generate,
        AiMode::Explain,
        AiMode::Fix,
        AiMode::Optimize,
        AiMode::ReviewSafety,
        AiMode::ToPostgres,
        AiMode::ToMySql,
        AiMode::ToSqlite,
    ];

    /// Stable name stored with a saved conversation.
    fn key(self) -> &'static str {
        match self {
            AiMode::Generate => "generate",
            AiMode::Explain => "explain",
            AiMode::Fix => "fix",
            AiMode::Optimize => "optimize",
            AiMode::ReviewSafety => "review",
            AiMode::ToPostgres => "to_postgres",
            AiMode::ToMySql => "to_mysql",
            AiMode::ToSqlite => "to_sqlite",
        }
    }

    fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|m| m.key() == key)
            .unwrap_or(AiMode::Generate)
    }

    fn label(self) -> &'static str {
        match self {
            AiMode::Generate => "Ask / write SQL",
            AiMode::Explain => "Explain query",
            AiMode::Fix => "Fix an error",
            AiMode::Optimize => "Optimize query",
            AiMode::ReviewSafety => "Review Prod safety",
            AiMode::ToPostgres => "Convert to PostgreSQL",
            AiMode::ToMySql => "Convert to MySQL",
            AiMode::ToSqlite => "Convert to SQLite",
        }
    }

    fn placeholder(self, database: &str) -> String {
        match self {
            AiMode::Generate => {
                format!("Ask about {database}… (Enter to send, Shift+Enter for a new line)")
            }
            AiMode::Fix => "Paste the failing query…".to_owned(),
            _ => "Paste the SQL…".to_owned(),
        }
    }

    /// The task for `text` (and `error` in Fix mode).
    fn task(self, text: String, error: String) -> AiTask {
        match self {
            AiMode::Generate => AiTask::GenerateSql { question: text },
            AiMode::Explain => AiTask::Explain { sql: text },
            AiMode::Fix => AiTask::FixError { sql: text, error },
            AiMode::Optimize => AiTask::Optimize {
                sql: text,
                plan: None,
            },
            AiMode::ReviewSafety => AiTask::ReviewSafety { sql: text },
            AiMode::ToPostgres => AiTask::ConvertDialect {
                sql: text,
                to: Dialect::Postgres,
            },
            AiMode::ToMySql => AiTask::ConvertDialect {
                sql: text,
                to: Dialect::MySql,
            },
            AiMode::ToSqlite => AiTask::ConvertDialect {
                sql: text,
                to: Dialect::Sqlite,
            },
        }
    }
}

/// What the chat asks of the workspace.
#[derive(Debug, Clone)]
pub enum AiChatEvent {
    OpenSettings,
    Close,
}

/// One question and its answer.
struct Turn {
    mode: AiMode,
    /// What the user typed.
    question: String,
    error_text: String,
    /// The user message as sent (kept for follow-ups).
    sent: String,
    answer: String,
    sql: Option<String>,
    validation: Option<AiSqlValidation>,
    /// Tables and columns of the SQL that the database does not have.
    unknown: Vec<String>,
    /// `unknown` was computed against a loaded catalog.
    catalog_checked: bool,
    model: Option<String>,
    /// Why the answer failed.
    failed: Option<String>,
    running: bool,
    /// Tables sent / tables in the database.
    tables: (usize, usize),
}

/// A chat about one database of one connection, kept on disk.
struct Conversation {
    id: String,
    title: String,
    /// Connection + database (see [`AiChat::key`]).
    scope: String,
    created: i64,
    updated: i64,
    pinned: bool,
    turns: Vec<Turn>,
}

const SCOPE_SEP: char = '\u{1f}';

fn now_ms() -> i64 {
    rowlens_config::HistoryEntry::now_ms()
}

impl Conversation {
    fn from_saved(c: SavedChat) -> Self {
        Self {
            scope: format!("{}{SCOPE_SEP}{}", c.connection_id, c.database),
            id: c.id,
            title: c.title,
            created: c.created,
            updated: c.updated,
            pinned: c.pinned,
            turns: c
                .turns
                .into_iter()
                .map(|t| Turn {
                    mode: AiMode::from_key(&t.mode),
                    question: t.question,
                    error_text: t.error_text,
                    sent: t.sent,
                    answer: t.answer,
                    sql: t.sql,
                    validation: None,
                    unknown: Vec::new(),
                    catalog_checked: false,
                    model: t.model,
                    failed: t.failed,
                    running: false,
                    tables: (t.tables_sent, t.tables_total),
                })
                .collect(),
        }
    }

    /// What is stored: finished turns only (an answer still streaming is not).
    fn to_saved(&self) -> SavedChat {
        let (connection_id, database) = self
            .scope
            .split_once(SCOPE_SEP)
            .map_or((String::new(), String::new()), |(a, b)| {
                (a.to_owned(), b.to_owned())
            });
        SavedChat {
            id: self.id.clone(),
            title: self.title.clone(),
            connection_id,
            database,
            created: self.created,
            updated: self.updated,
            pinned: self.pinned,
            turns: self
                .turns
                .iter()
                .filter(|t| !t.running)
                .map(|t| SavedTurn {
                    mode: t.mode.key().to_owned(),
                    question: t.question.clone(),
                    error_text: t.error_text.clone(),
                    sent: t.sent.clone(),
                    answer: t.answer.clone(),
                    sql: t.sql.clone(),
                    model: t.model.clone(),
                    failed: t.failed.clone(),
                    tables_sent: t.tables.0,
                    tables_total: t.tables.1,
                })
                .collect(),
        }
    }

    /// Finished turns, for the next request.
    fn history(&self) -> Vec<Exchange> {
        self.turns
            .iter()
            .filter(|t| !t.running && t.failed.is_none() && !t.answer.is_empty())
            .map(|t| Exchange {
                user: t.sent.clone(),
                assistant: t.answer.clone(),
            })
            .collect()
    }

    /// Text that tells which tables matter: the last questions and SQL.
    fn hints(&self, question: &str) -> String {
        let mut hints = question.to_owned();
        for t in self.turns.iter().rev().take(HINT_TURNS) {
            hints.push('\n');
            hints.push_str(&t.question);
            if let Some(sql) = &t.sql {
                hints.push('\n');
                hints.push_str(sql);
            }
        }
        hints
    }
}

/// The running request: which conversation and turn it fills.
struct Running {
    /// Id of the conversation.
    chat: String,
    turn: usize,
    _task: Task<()>,
}

pub struct AiChat {
    ctx: Option<ToolContext>,
    /// Database the active console works in (`None`: the default).
    database: Option<String>,
    /// The console the assistant was opened from: its statement is what
    /// "this query" means.
    console: Option<Entity<ConsoleTab>>,
    conversations: Vec<Conversation>,
    /// The conversation shown for each scope (`None`: a new one is started
    /// with the next question). A scope that is absent shows its latest.
    active: HashMap<String, Option<String>>,
    store: AiChatStore,
    /// Number of the newest snapshot handed to a writer: only that one is
    /// written (older writes still waiting are skipped).
    save_generation: Arc<AtomicU64>,
    /// One write of `ai_chats.json` at a time (they share its `.tmp` file).
    save_lock: Arc<std::sync::Mutex<()>>,
    /// The list of earlier conversations is open instead of the chat.
    list_open: bool,
    filter: Entity<InputState>,
    /// "Delete all" was clicked once and waits for its confirmation.
    confirm_delete_all: bool,
    mode: Entity<SelectState<SearchableVec<Choice<AiMode>>>>,
    input: Entity<TextareaState>,
    error: Entity<TextareaState>,
    running: Option<Running>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AiChatEvent> for AiChat {}

impl AiChat {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mode = cx.new(|cx| {
            let items = AiMode::ALL
                .iter()
                .map(|m| Choice::new(*m, m.label()))
                .collect::<Vec<_>>();
            SelectState::new(items, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .auto_grow(2, 10)
        });
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats…"));
        let error = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder("Error message from the server")
        });
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = event {
                    this.send(window, cx);
                }
            }),
            cx.observe(&mode, |_, _, cx| cx.notify()),
            crate::live_input::on_text_change(&filter, window, cx, |_, _, _, cx| cx.notify()),
        ];
        // A damaged file stays untouched (`.bak` copy): chats of this run
        // are then kept in memory only.
        let store = AiChatStore::load_default().unwrap_or_else(|e| {
            tracing::warn!("AI chats not loaded: {e}");
            AiChatStore::in_memory()
        });
        let conversations = store
            .list()
            .into_iter()
            .cloned()
            .map(Conversation::from_saved)
            .collect();
        Self {
            ctx: None,
            database: None,
            console: None,
            conversations,
            active: HashMap::new(),
            store,
            save_generation: Arc::new(AtomicU64::new(0)),
            save_lock: Arc::new(std::sync::Mutex::new(())),
            list_open: false,
            filter,
            confirm_delete_all: false,
            mode,
            input,
            error,
            running: None,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Point the chat at the connected server (or none) and the active
    /// console's database.
    pub fn set_target(
        &mut self,
        ctx: Option<ToolContext>,
        database: Option<String>,
        console: Option<Entity<ConsoleTab>>,
        cx: &mut Context<Self>,
    ) {
        let same_source = match (&self.ctx, &ctx) {
            (Some(a), Some(b)) => Arc::ptr_eq(&a.source, &b.source),
            (None, None) => true,
            _ => false,
        };
        if !same_source {
            // A request for the old connection is dropped with it.
            self.running = None;
            for t in self.conversations.iter_mut().flat_map(|c| &mut c.turns) {
                t.running = false;
            }
        }
        self.ctx = ctx;
        self.database = database;
        self.console = console;
        self.list_open = false;
        self.confirm_delete_all = false;
        self.revalidate(cx);
        cx.notify();
    }

    /// Start a question from a console: `sql` goes in the box with the
    /// matching mode (Explain for a statement, Ask otherwise).
    pub fn seed(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        let mode = if sql.trim().is_empty() {
            AiMode::Generate
        } else {
            AiMode::Explain
        };
        if !sql.trim().is_empty() {
            self.input.update(cx, |i, cx| i.set_value(sql, window, cx));
        }
        let ix = AiMode::ALL.iter().position(|m| *m == mode).unwrap_or(0);
        self.mode.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::new(ix)), window, cx)
        });
        self.input.update(cx, |i, cx| i.focus(window, cx));
        cx.notify();
    }

    fn mode(&self, cx: &App) -> AiMode {
        self.mode
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(AiMode::Generate)
    }

    /// The database shown to the user.
    fn database_name(&self, cx: &App) -> String {
        self.database
            .clone()
            .or_else(|| {
                let ctx = self.ctx.as_ref()?;
                ctx.databases.read(cx).default_name().map(str::to_owned)
            })
            // A SQLite database is a file path: its name is enough here.
            .map(|name| {
                std::path::Path::new(&name)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or(name)
            })
            .unwrap_or_else(|| match self.ctx.as_ref().map(|c| c.kind()) {
                Some(DriverKind::Sqlite) => "this SQLite file".to_owned(),
                _ => "this database".to_owned(),
            })
    }

    /// Conversation key: connection + database.
    fn key(&self, _cx: &App) -> Option<String> {
        let ctx = self.ctx.as_ref()?;
        // `None` is the default database whatever its name, so the key does
        // not change when that name arrives after the first question.
        let db = self.database.clone().unwrap_or_default();
        Some(format!("{}\u{1f}{db}", ctx.source.id))
    }

    /// Text in the question box.
    pub fn input_text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    fn config(&self, cx: &App) -> AiConfig {
        let s = &settings(cx).ai;
        let provider = provider_from_choice(s.provider);
        let model = if s.model.trim().is_empty() {
            provider.default_model().to_owned()
        } else {
            s.model.clone()
        };
        let base_url = std::env::var("ROWLENS_AI_BASE_URL")
            .ok()
            .filter(|u| !u.trim().is_empty())
            .or_else(|| (!s.base_url.trim().is_empty()).then(|| s.base_url.clone()))
            .unwrap_or_else(|| provider.default_base_url().to_owned());
        AiConfig {
            enabled: s.enabled,
            provider,
            api_key: None, // read off the UI thread when sending
            model,
            effort: s.effort.clone(),
            base_url,
            allow_production: s.allow_production,
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One request at a time.
        if self.running.is_some() {
            return;
        }
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let mode = self.mode(cx);
        let error_text = self.error.read(cx).value().trim().to_string();
        if self.ask(mode, text, error_text, window, cx) {
            self.input.update(cx, |i, cx| i.set_value("", window, cx));
            if mode == AiMode::Fix {
                self.error.update(cx, |i, cx| i.set_value("", window, cx));
            }
        }
    }

    /// Ask again a turn that failed or was stopped.
    fn retry(&mut self, turn: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(id) = self.active_id(cx) else {
            return;
        };
        let Some(conversation) = self.chat_mut(&id) else {
            return;
        };
        if turn >= conversation.turns.len() {
            return;
        }
        let old = conversation.turns.remove(turn);
        self.ask(old.mode, old.question, old.error_text, window, cx);
    }

    /// Add a turn and start answering it. `false` when nothing was sent
    /// (the reason is shown in the panel).
    fn ask(
        &mut self,
        mode: AiMode,
        text: String,
        error_text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(ctx), Some(key)) = (self.ctx.clone(), self.key(cx)) else {
            return false;
        };
        let mut config = self.config(cx);
        let production = ctx.source.environment == Environment::Production;
        // Settings are checked before the key is even read: a disabled
        // assistant sends nothing.
        let probe = AiContext {
            dialect: ctx.dialect(),
            database: None,
            schema: String::new(),
            production,
            editor_sql: None,
        };
        if let Err(e) = rowlens_ai::check_allowed(
            &AiConfig {
                api_key: Some("-".into()),
                ..config.clone()
            },
            &probe,
        ) {
            window.push_notification(Notification::warning(e.to_string()), cx);
            return false;
        }

        let task_text = text.clone();
        let task = mode.task(text.clone(), error_text.clone());
        let chat_id = self.chat_for_question(&key, &text, cx);
        let Some(conversation) = self.chat_mut(&chat_id) else {
            return false;
        };
        conversation.updated = now_ms();
        let history = conversation.history();
        let hints = conversation.hints(&text);
        conversation.turns.push(Turn {
            mode,
            question: text,
            error_text,
            sent: String::new(),
            answer: String::new(),
            sql: None,
            validation: None,
            unknown: Vec::new(),
            catalog_checked: false,
            model: None,
            failed: None,
            running: true,
            tables: (0, 0),
        });
        let turn = conversation.turns.len() - 1;
        self.scroll.scroll_to_bottom();
        cx.notify();

        let send_schema = settings(cx).ai.send_schema;
        // The statement in the editor, unless it is what is being asked
        // about. It may hold literal values, so it goes with the schema
        // context and is not sent when that is turned off.
        let editor_sql = send_schema
            .then_some(self.console.as_ref())
            .flatten()
            .and_then(|c| c.read(cx).current_statement(cx))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && *s != task_text.trim())
            .map(|s| s.chars().take(4000).collect::<String>());
        let database = self.database.clone();
        let database_name = self.database_name(cx);
        let kind = ctx.kind();
        let task_key = chat_id.clone();
        let job = cx.spawn_in(window, async move |this, cx| {
            // 1. The database's schemas, loaded if needed.
            let schema = if send_schema {
                load_schema_context(&ctx, database.as_deref(), kind, &hints, cx).await
            } else {
                SchemaContext::default()
            };
            let ai_ctx = AiContext {
                dialect: ctx.dialect(),
                database: Some(database_name),
                schema: schema.text.clone(),
                production,
                editor_sql,
            };
            let sent = rowlens_ai::build_prompt(&task, &ai_ctx, &history).user;
            this.update(cx, |this, cx| {
                if let Some(t) = this.turn_mut(&task_key, turn) {
                    t.sent = sent;
                    t.tables = (schema.tables_sent, schema.tables_total);
                }
                cx.notify();
            })
            .ok();

            // 2. The request, streamed.
            let provider = config.provider;
            let (tx, mut rx) = mpsc::unbounded::<String>();
            let request = crate::runtime::run(async move {
                config.api_key = tokio::task::spawn_blocking(move || stored_key(provider))
                    .await
                    .map_err(|e| Error::Connect(e.to_string()))?;
                rowlens_ai::ask_with_history(&config, &ai_ctx, &history, &task, |text| {
                    tx.unbounded_send(text.to_owned()).ok();
                })
                .await
                .map_err(|e: AiError| Error::Connect(e.to_string()))
            });
            let mut request = std::pin::pin!(request.fuse());
            let result = loop {
                futures::select_biased! {
                    text = rx.next() => if let Some(text) = text {
                        this.update(cx, |this, cx| this.append(&task_key, turn, &text, cx)).ok();
                    },
                    result = request.as_mut() => break result,
                }
            };
            // Text that arrived just before the end.
            while let Ok(text) = rx.try_recv() {
                this.update(cx, |this, cx| this.append(&task_key, turn, &text, cx))
                    .ok();
            }
            this.update(cx, |this, cx| this.finish(&task_key, turn, result, cx))
                .ok();
        });
        self.running = Some(Running {
            chat: chat_id,
            turn,
            _task: job,
        });
        true
    }

    fn chat_mut(&mut self, id: &str) -> Option<&mut Conversation> {
        self.conversations.iter_mut().find(|c| c.id == id)
    }

    fn turn_mut(&mut self, chat: &str, turn: usize) -> Option<&mut Turn> {
        self.chat_mut(chat)?.turns.get_mut(turn)
    }

    /// The id of the conversation shown for the current scope: the one
    /// picked, else the latest of the scope (`None`: a new chat).
    fn active_id(&self, cx: &App) -> Option<String> {
        let key = self.key(cx)?;
        match self.active.get(&key) {
            Some(choice) => choice.clone(),
            None => self
                .conversations
                .iter()
                .filter(|c| c.scope == key)
                .max_by_key(|c| c.updated)
                .map(|c| c.id.clone()),
        }
    }

    /// The conversation a question is added to; a new one when none is
    /// active.
    fn chat_for_question(&mut self, key: &str, text: &str, cx: &App) -> String {
        if let Some(id) = self.active_id(cx)
            && self.conversations.iter().any(|c| c.id == id)
        {
            return id;
        }
        let now = now_ms();
        let id = new_id();
        self.conversations.push(Conversation {
            id: id.clone(),
            title: SavedChat::title_from(text),
            scope: key.to_owned(),
            created: now,
            updated: now,
            pinned: false,
            turns: Vec::new(),
        });
        self.active.insert(key.to_owned(), Some(id.clone()));
        id
    }

    /// Check the SQL of answers: read-only or not, and whether it names
    /// tables or columns the database does not have.
    /// Only the current scope's chats: the others belong to another
    /// connection or database, with another dialect and catalog.
    fn revalidate(&mut self, cx: &App) {
        let Some(key) = self.key(cx) else { return };
        let Some(ctx) = &self.ctx else { return };
        let dialect = ctx.dialect();
        let catalog = ctx
            .databases
            .read(cx)
            .existing(self.database.as_deref())
            .map(|m| m.read(cx).catalog())
            .filter(|c| c.schemas.iter().any(|s| s.tables.is_some()));
        let turns = self
            .conversations
            .iter_mut()
            .filter(|c| c.scope == key)
            .flat_map(|c| &mut c.turns);
        for t in turns {
            if t.running {
                continue;
            }
            let Some(sql) = &t.sql else { continue };
            if t.validation.is_none() {
                t.validation = Some(rowlens_sql::validate_generated_sql(sql, dialect));
            }
            // Checked again once the catalog has loaded.
            if !t.catalog_checked
                && let Some(catalog) = &catalog
            {
                t.unknown = rowlens_sql::unknown_references(sql, dialect, catalog);
                t.catalog_checked = true;
            }
        }
    }

    /// Write the conversation to disk (when saving is on) after a change.
    /// With saving off nothing new is written, not even to a chat saved
    /// earlier; only removals still reach the disk.
    fn persist(&mut self, id: &str, cx: &mut Context<Self>) {
        let save = settings(cx).ai.save_chats;
        match self.conversations.iter().find(|c| c.id == id) {
            Some(c) if !c.turns.is_empty() => {
                if !save {
                    return;
                }
                self.store.upsert(c.to_saved());
            }
            _ => {
                self.store.remove(id);
            }
        }
        self.write_store(cx);
    }

    fn write_store(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let generation = self.save_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let latest = self.save_generation.clone();
        let lock = self.save_lock.clone();
        cx.background_spawn(async move {
            let save = move || {
                let _one_at_a_time = lock.lock().unwrap_or_else(|e| e.into_inner());
                // A newer snapshot is on its way: it is the one to write.
                if latest.load(Ordering::SeqCst) != generation {
                    return Ok(());
                }
                store.save()
            };
            match crate::runtime::blocking(save).await {
                Ok(Err(e)) => tracing::warn!("AI chats not saved: {e}"),
                Err(e) => tracing::warn!("AI chats not saved: {e}"),
                Ok(Ok(())) => {}
            }
        })
        .detach();
    }

    /// Start a new chat for the current scope (saved with its first question).
    fn new_chat(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.key(cx) {
            self.active.insert(key, None);
        }
        self.list_open = false;
        cx.notify();
    }

    fn open_chat(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(key) = self.key(cx) {
            self.active.insert(key, Some(id));
        }
        self.list_open = false;
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn toggle_list(&mut self, cx: &mut Context<Self>) {
        self.list_open = !self.list_open;
        self.confirm_delete_all = false;
        cx.notify();
    }

    fn delete_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        self.forget_chat(id);
        self.write_store(cx);
        cx.notify();
    }

    /// Drop a conversation from memory and from the store, without writing.
    fn forget_chat(&mut self, id: &str) {
        if self.running.as_ref().is_some_and(|r| r.chat == id) {
            self.running = None;
        }
        self.conversations.retain(|c| c.id != id);
        self.store.remove(id);
    }

    /// Every conversation of the current database.
    fn delete_all(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.key(cx) else { return };
        let ids: Vec<String> = self
            .conversations
            .iter()
            .filter(|c| c.scope == key)
            .map(|c| c.id.clone())
            .collect();
        for id in &ids {
            self.forget_chat(id);
        }
        // One write for all of them.
        self.write_store(cx);
        self.active.insert(key, None);
        self.confirm_delete_all = false;
        cx.notify();
    }

    fn delete_turn(&mut self, id: &str, turn: usize, cx: &mut Context<Self>) {
        // The running request fills its turn by index: removing an earlier
        // turn would move it.
        if self.running.as_ref().is_some_and(|r| r.chat == id) {
            return;
        }
        let Some(c) = self.chat_mut(id) else { return };
        if turn >= c.turns.len() || c.turns[turn].running {
            return;
        }
        c.turns.remove(turn);
        let empty = c.turns.is_empty();
        if empty {
            self.delete_chat(id, cx);
        } else {
            self.persist(id, cx);
        }
        cx.notify();
    }

    fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.chat_mut(id) {
            c.pinned = !c.pinned;
            self.persist(id, cx);
        }
        cx.notify();
    }

    fn copy_chat(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.conversations.iter().find(|c| c.id == id) {
            cx.write_to_clipboard(ClipboardItem::new_string(c.to_saved().to_markdown()));
            window.push_notification(Notification::info("Conversation copied as Markdown"), cx);
        }
    }

    fn append(&mut self, key: &str, turn: usize, text: &str, cx: &mut Context<Self>) {
        if let Some(t) = self.turn_mut(key, turn) {
            t.answer.push_str(text);
            self.scroll.scroll_to_bottom();
            cx.notify();
        }
    }

    fn finish(
        &mut self,
        key: &str,
        turn: usize,
        result: Result<Answer, Error>,
        cx: &mut Context<Self>,
    ) {
        if let Some(t) = self.turn_mut(key, turn) {
            t.running = false;
            match result {
                Ok(answer) => {
                    t.answer = answer.text;
                    t.sql = answer.sql;
                    // Checked again by `revalidate` (it also compares the
                    // names with the schema).
                    t.validation = None;
                    t.catalog_checked = false;
                    t.model = answer.model;
                }
                Err(e) => {
                    tracing::warn!("AI request failed: {e}");
                    t.failed = Some(friendly_error(&e.to_string()));
                }
            }
        }
        self.running = None;
        self.revalidate(cx);
        self.persist(key, cx);
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = self.running.take()
            && let Some(t) = self.turn_mut(&running.chat, running.turn)
        {
            t.running = false;
            if t.answer.is_empty() {
                t.failed = Some("Stopped.".into());
            }
            self.persist(&running.chat.clone(), cx);
        }
        cx.notify();
    }
}

/// Load the schemas `database` needs (waiting up to [`SCHEMA_WAIT`]) and
/// describe them, most relevant tables first.
async fn load_schema_context(
    ctx: &ToolContext,
    database: Option<&str>,
    kind: DriverKind,
    hints: &str,
    cx: &mut AsyncWindowContext,
) -> SchemaContext {
    let meta = ctx.databases.update(cx, |d, cx| d.metadata(database, cx));
    // MySQL databases are schemas of one shared catalog.
    let only = match kind {
        DriverKind::MySql => database.map(str::to_owned).or_else(|| {
            ctx.databases
                .read_with(cx, |d, _| d.default_name().map(str::to_owned))
        }),
        _ => None,
    };
    let deadline = Instant::now() + SCHEMA_WAIT;
    loop {
        // Ask for every schema in scope; `Some` once they are all loaded
        // (or failed).
        let ready = meta.update(cx, |m, cx| {
            match &m.status {
                MetaStatus::Ready => {}
                MetaStatus::Loading => return None,
                MetaStatus::Disconnected | MetaStatus::Failed(_) => {
                    return Some((Arc::new(Catalog::default()), Vec::new(), Vec::new()));
                }
            }
            let catalog = m.catalog();
            let scope: Vec<String> = catalog
                .schemas
                .iter()
                .map(|s| s.name.clone())
                .filter(|s| match &only {
                    Some(o) => o == s,
                    None => !is_system_schema(s),
                })
                .collect();
            let mut pending = false;
            for s in &scope {
                let loaded = catalog.schema(s).is_some_and(|s| s.tables.is_some());
                if !loaded && m.error(s).is_none() {
                    m.ensure_schema(s, cx);
                    pending = true;
                }
            }
            (!pending).then(|| (catalog, scope, m.ai_foreign_keys()))
        });
        if let Some((catalog, scope, fks)) = ready {
            // A first pass without details tells which schemas the chosen
            // tables are in: only those have their details loaded.
            let first = build_context(&catalog, &scope, &fks, Vec::new(), hints, cx).await;
            let wanted: Vec<String> = first.schemas.into_iter().take(MAX_DETAIL_SCHEMAS).collect();
            // Comments, defaults, indexes and CHECK rules, when they arrive
            // in time.
            let detail_deadline = Instant::now() + DETAIL_WAIT;
            let details = loop {
                let done = meta.update(cx, |m, cx| {
                    let mut pending = false;
                    for s in &wanted {
                        match m.objects(s) {
                            None => {
                                m.ensure_objects(s, cx);
                                pending = true;
                            }
                            Some(crate::metadata::ObjectsState::Loading(_)) => pending = true,
                            _ => {}
                        }
                    }
                    !pending
                });
                if done || Instant::now() >= detail_deadline {
                    break meta.read_with(cx, |m, _| m.ai_table_details());
                }
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
            };
            return build_context(&catalog, &scope, &fks, details, hints, cx).await;
        }
        if Instant::now() >= deadline {
            // Send what is loaded so far rather than nothing.
            let (catalog, fks) = meta.read_with(cx, |m, _| (m.catalog(), m.ai_foreign_keys()));
            let scope: Vec<String> = only.clone().into_iter().collect();
            return build_context(&catalog, &scope, &fks, Vec::new(), hints, cx).await;
        }
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
    }
}

/// [`rowlens_sql::build_detailed_schema_context`] off the UI thread: on a
/// large catalog it takes a while.
async fn build_context(
    catalog: &Arc<Catalog>,
    scope: &[String],
    fks: &[AiForeignKey],
    details: Vec<AiTableDetail>,
    hints: &str,
    cx: &mut AsyncWindowContext,
) -> SchemaContext {
    let catalog = catalog.clone();
    let scope = scope.to_vec();
    let fks = fks.to_vec();
    let hints = hints.to_owned();
    cx.background_spawn(async move {
        let scope: Vec<&str> = scope.iter().map(String::as_str).collect();
        rowlens_sql::build_detailed_schema_context(
            &catalog,
            &scope,
            &fks,
            &details,
            &hints,
            MAX_CONTEXT_TABLES,
            MAX_CONTEXT_CHARS,
        )
    })
    .await
}

/// A sentence the user can act on, from a raw request error.
fn friendly_error(raw: &str) -> String {
    let message = raw.trim_start_matches("connection failed: ").to_owned();
    let lower = message.to_lowercase();
    if lower.contains("api error 401") || lower.contains("api error 403") {
        "The API key was rejected. Check it in Settings → AI Assistant.".into()
    } else if lower.contains("api error 429") {
        "The AI service is rate limiting requests. Wait a moment and retry.".into()
    } else if lower.contains("api error 5") || lower.contains("overloaded") {
        "The AI service is busy right now. Retry in a moment.".into()
    } else if lower.contains("cannot reach") {
        "Cannot reach the AI service. Check your network or the base URL in Settings.".into()
    } else {
        message
    }
}

impl Render for AiChat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Names are compared with the schema once it has loaded.
        self.revalidate(cx);
        let theme = cx.theme().clone();
        let enabled = settings(cx).ai.enabled;
        let connected = self.ctx.is_some();
        let database = self.database_name(cx);
        let mode = self.mode(cx);
        let running = self.running.is_some();
        let active_id = self.active_id(cx);
        let conversation = active_id
            .as_ref()
            .and_then(|id| self.conversations.iter().find(|c| &c.id == id));
        let has_turns = conversation.is_some_and(|c| !c.turns.is_empty());
        let can_send = enabled && connected && !running;

        let muted = |text: SharedString| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };

        // Header: what the assistant talks about.
        let context_line: SharedString = match conversation.and_then(|c| c.turns.last()) {
            Some(t) if t.tables.1 > 0 => format!(
                "{} of {} tables sent · schema only, never query results",
                t.tables.0, t.tables.1
            )
            .into(),
            _ => "Only schema metadata is sent, never query results".into(),
        };
        let header = v_flex()
            .px_3()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("AI ASSISTANT"),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("ai-new")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(IconName::Plus)
                            .tooltip("New chat")
                            .disabled(!connected)
                            .pointer_if(connected)
                            .on_click(cx.listener(|this, _, _, cx| this.new_chat(cx))),
                    )
                    .child(
                        Button::new("ai-history")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(IconName::Clock)
                            .tooltip("Earlier chats")
                            .selected(self.list_open)
                            .disabled(!connected)
                            .pointer_if(connected)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_list(cx))),
                    )
                    .child(
                        Button::new("ai-clear")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(crate::icons::DELETE)
                            .tooltip("Delete this chat")
                            .disabled(!has_turns)
                            .pointer_if(has_turns)
                            .on_click({
                                let id = active_id.clone();
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(id) = &id {
                                        this.delete_chat(id, cx);
                                        this.new_chat(cx);
                                    }
                                })
                            }),
                    )
                    .child(
                        Button::new("ai-close")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Hide the assistant")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(AiChatEvent::Close))),
                    ),
            )
            .when(connected, |el| {
                el.child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .child(
                            Icon::new(IconName::Crosshair)
                                .small()
                                .text_color(theme.primary),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_semibold()
                                .child(database.clone()),
                        ),
                )
                .child(muted(context_line))
            });

        // Body: the conversation, or what to do first.
        let body: AnyElement = if !connected {
            notice("Connect to a database to ask about it.", None, &theme, cx)
        } else if !enabled {
            notice(
                "The assistant is off. Turn it on and add an API key in Settings → AI Assistant.",
                Some(
                    Button::new("ai-settings")
                        .cursor_pointer()
                        .small()
                        .icon(crate::icons::SETTINGS)
                        .label("Open Settings")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(AiChatEvent::OpenSettings))),
                ),
                &theme,
                cx,
            )
        } else if self.list_open {
            self.render_list(active_id.as_deref(), &theme, cx)
        } else if let Some(conversation) = conversation.filter(|c| !c.turns.is_empty()) {
            let chat_id = conversation.id.clone();
            let turns: Vec<AnyElement> = conversation
                .turns
                .iter()
                .enumerate()
                .map(|(ix, t)| render_turn(ix, &chat_id, t, running, &theme, cx))
                .collect();
            div()
                .id("ai-turns")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(v_flex().p_3().gap_3().children(turns))
                .into_any_element()
        } else {
            v_flex()
                .p_3()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .child(format!("Ask anything about {database}.")),
                )
                .child(muted(
                    "The assistant reads its tables, columns and keys, answers in your \
                     language and suggests SQL you can insert or run. Follow-up questions \
                     keep the context."
                        .into(),
                ))
                .child(muted("Try: “Doanh thu theo tháng của từng khách hàng”, “Which tables reference orders?”".into()))
                .into_any_element()
        };

        // Footer: mode, input, send.
        let footer = v_flex()
            .p_2()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(crate::pick::select(&self.mode)),
                    )
                    .child(if running {
                        Button::new("ai-stop")
                            .cursor_pointer()
                            .small()
                            .icon(crate::icons::STOP)
                            .label("Stop")
                            .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                    } else {
                        Button::new("ai-send")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::SEND)
                            .label("Send")
                            .disabled(!can_send)
                            .pointer_if(can_send)
                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                    }),
            )
            .when(mode == AiMode::Fix, |el| {
                el.child(Textarea::new(&self.error).small())
            })
            .child(
                Textarea::new(&self.input)
                    .small()
                    .disabled(!enabled || !connected),
            )
            .child(muted(mode.placeholder(&database).into()));

        v_flex()
            .size_full()
            .min_w_0()
            .bg(theme.background)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .child(footer)
    }
}

impl AiChat {
    /// The earlier chats of the current database: search, open, pin, copy,
    /// delete.
    fn render_list(
        &self,
        active: Option<&str>,
        theme: &gpui_kit::component::theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = self.key(cx).unwrap_or_default();
        let needle = self.filter.read(cx).value().trim().to_lowercase();
        let mut chats: Vec<&Conversation> = self
            .conversations
            .iter()
            .filter(|c| c.scope == key && !c.turns.is_empty() && to_saved_contains(c, &needle))
            .collect();
        chats.sort_by_key(|c| (std::cmp::Reverse(c.pinned), std::cmp::Reverse(c.updated)));
        let total = self.conversations.iter().filter(|c| c.scope == key).count();

        let rows: Vec<AnyElement> = chats
            .iter()
            .enumerate()
            .map(|(ix, c)| {
                let id = c.id.clone();
                let (open_id, pin_id, copy_id, del_id) =
                    (id.clone(), id.clone(), id.clone(), id.clone());
                let is_active = active == Some(c.id.as_str());
                h_flex()
                    .id(("ai-chat-row", ix))
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(theme.secondary))
                    .hover(|el| el.bg(theme.secondary))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_chat(open_id.clone(), cx)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_sm().child(c.title.clone()))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                format!(
                                    "{} · {}",
                                    crate::results::plural(c.turns.len(), "message"),
                                    ago(c.updated)
                                ),
                            )),
                    )
                    .child(
                        Button::new(("ai-pin", ix))
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(if c.pinned {
                                IconName::StarOff
                            } else {
                                IconName::Star
                            })
                            .tooltip(if c.pinned { "Unpin" } else { "Pin to the top" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_pin(&pin_id, cx)
                            })),
                    )
                    .child(
                        Button::new(("ai-copy-chat", ix))
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(IconName::Copy)
                            .tooltip("Copy the chat as Markdown")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.copy_chat(&copy_id, window, cx)
                            })),
                    )
                    .child(
                        Button::new(("ai-del-chat", ix))
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(crate::icons::DELETE)
                            .tooltip("Delete this chat")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.delete_chat(&del_id, cx)
                            })),
                    )
                    .into_any_element()
            })
            .collect();

        let empty = rows.is_empty();
        let confirm = self.confirm_delete_all;
        v_flex()
            .size_full()
            .p_2()
            .gap_2()
            .child(Input::new(&self.filter).small())
            .child(
                div()
                    .id("ai-chat-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(v_flex().gap_1().children(rows))
                    .when(empty, |el| {
                        el.child(
                            div()
                                .p_2()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(if total == 0 {
                                    "No saved chats for this database yet."
                                } else {
                                    "No chat matches."
                                }),
                        )
                    }),
            )
            .when(total > 0, |el| {
                el.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("ai-delete-all")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .icon(crate::icons::DELETE)
                                .label(if confirm {
                                    "Click again to delete all"
                                } else {
                                    "Delete all chats"
                                })
                                .when(confirm, |b| b.danger())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.confirm_delete_all {
                                        this.delete_all(cx);
                                    } else {
                                        this.confirm_delete_all = true;
                                        cx.notify();
                                    }
                                })),
                        )
                        .when(confirm, |el| {
                            el.child(
                                Button::new("ai-delete-cancel")
                                    .cursor_pointer()
                                    .small()
                                    .ghost()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_delete_all = false;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

fn to_saved_contains(c: &Conversation, needle: &str) -> bool {
    needle.is_empty()
        || c.title.to_lowercase().contains(needle)
        || c.turns.iter().any(|t| {
            t.question.to_lowercase().contains(needle) || t.answer.to_lowercase().contains(needle)
        })
}

/// "5 min ago", "3 h ago", "2 d ago".
fn ago(ms: i64) -> String {
    let secs = ((now_ms() - ms) / 1000).max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86399 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86400),
    }
}

/// A centered message with an optional action, for the empty states.
fn notice(
    text: &'static str,
    action: Option<Button>,
    theme: &gpui_kit::component::theme::Theme,
    _: &mut Context<AiChat>,
) -> AnyElement {
    v_flex()
        .p_4()
        .gap_2()
        .items_start()
        .child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text),
        )
        .children(action)
        .into_any_element()
}

fn render_turn(
    ix: usize,
    chat_id: &str,
    t: &Turn,
    busy: bool,
    theme: &gpui_kit::component::theme::Theme,
    cx: &mut Context<AiChat>,
) -> AnyElement {
    let question = v_flex()
        .self_end()
        .max_w(relative(0.9))
        .px_2()
        .py_1()
        .gap_1()
        .rounded_md()
        .bg(theme.secondary)
        .when(t.mode != AiMode::Generate, |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t.mode.label()),
            )
        })
        .child(
            div()
                .text_sm()
                .whitespace_normal()
                .child(t.question.clone()),
        )
        .when(!t.error_text.is_empty(), |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(t.error_text.clone()),
            )
        });

    let answer: AnyElement = if t.answer.is_empty() && t.running {
        div()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(if t.sent.is_empty() {
                "Reading the schema…"
            } else {
                "Thinking…"
            })
            .into_any_element()
    } else {
        TextView::markdown(("ai-answer", ix), t.answer.clone())
            .selectable(true)
            .text_sm()
            .into_any_element()
    };

    let verdict = t.validation.as_ref().map(|v| {
        if !t.unknown.is_empty() {
            (
                format!(
                    "⚠ not in this database: {}. The query may fail: check the names.",
                    t.unknown.join(", ")
                ),
                theme.warning,
            )
        } else if !v.syntax_errors.is_empty() {
            (format!("⚠ {}", v.syntax_errors.join("; ")), theme.danger)
        } else if v.is_safe_to_preview {
            ("✓ read-only".to_string(), theme.success)
        } else {
            (
                "⚠ changes data or schema: review before running".to_string(),
                theme.warning,
            )
        }
    });

    let actions = t.sql.clone().filter(|_| !t.running).map(|sql| {
        h_flex()
            .gap_2()
            .flex_wrap()
            .children(verdict.map(|(text, color)| div().text_xs().text_color(color).child(text)))
            .child(div().flex_1())
            .child(
                Button::new(("ai-copy", ix))
                    .cursor_pointer()
                    .small()
                    .icon(IconName::Copy)
                    .label("Copy")
                    .tooltip("Copy the SQL, then paste it into a console")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(sql.clone()))
                    }),
            )
    });

    let failure = t.failed.clone().map(|why| {
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(why),
            )
            .child(
                Button::new(("ai-retry", ix))
                    .cursor_pointer()
                    .small()
                    .icon(crate::icons::RETRY)
                    .label("Retry")
                    .disabled(busy)
                    .pointer_if(!busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.retry(ix, window, cx))),
            )
    });

    v_flex()
        .gap_1()
        .min_w_0()
        .child(question)
        .when(!(t.answer.is_empty() && !t.running), |el| el.child(answer))
        .children(actions)
        .children(failure)
        .when(!t.running, |el| {
            let id = chat_id.to_owned();
            el.child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(t.model.clone().unwrap_or_default()),
                    )
                    .child(
                        Button::new(("ai-del-turn", ix))
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .icon(crate::icons::DELETE)
                            .tooltip("Delete this question and answer")
                            .disabled(busy)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.delete_turn(&id, ix, cx)),
                            ),
                    ),
            )
        })
        .into_any_element()
}
