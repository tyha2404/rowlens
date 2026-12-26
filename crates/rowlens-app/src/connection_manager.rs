//! The "Connections" dialog: list of saved connections on the left, the
//! editor form on the right, and Test / Save / Connect actions.

use crate::pointer::PointerExt as _;
use std::path::PathBuf;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::{
    ConnectionConfig, DriverKind, Environment, Product, SshAuth, SshConfig, SslMode,
};

use crate::connections::{self, Connections, Source, environment_tag};

/// A choice in one of the form's dropdowns.
#[derive(Clone)]
pub struct Choice<T: Clone + PartialEq + 'static> {
    pub(crate) value: T,
    pub(crate) title: SharedString,
    /// `(connection, database)` when the title is `connection / database`:
    /// the closed dropdown then shortens the connection first, so the
    /// database stays visible.
    split: Option<(SharedString, SharedString)>,
}

impl<T: Clone + PartialEq + 'static> Choice<T> {
    pub fn new(value: T, title: impl Into<SharedString>) -> Self {
        Self {
            value,
            title: title.into(),
            split: None,
        }
    }

    /// A choice naming a connection and one of its databases.
    pub fn scoped(
        value: T,
        connection: impl Into<SharedString>,
        database: impl Into<SharedString>,
    ) -> Self {
        let (connection, database) = (connection.into(), database.into());
        Self {
            value,
            title: format!("{connection} / {database}").into(),
            split: Some((connection, database)),
        }
    }
}

impl<T: Clone + PartialEq + 'static> SearchableListItem for Choice<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn display_title(&self) -> Option<AnyElement> {
        let (connection, database) = self.split.clone()?;
        Some(
            h_flex()
                .min_w_0()
                .gap_1()
                .child(div().min_w_0().truncate().opacity(0.7).child(connection))
                .child(div().flex_shrink_0().opacity(0.5).child("/"))
                .child(div().min_w(px(64.)).truncate().child(database))
                .into_any_element(),
        )
    }

    fn value(&self) -> &T {
        &self.value
    }
}

fn choices<T: Clone + PartialEq + std::fmt::Display + 'static>(values: &[T]) -> Vec<Choice<T>> {
    values
        .iter()
        .map(|v| Choice::new(v.clone(), v.to_string()))
        .collect()
}

/// A database product in the Type dropdown, shown with its driver's logo.
#[derive(Clone)]
pub struct KindChoice(Product);

impl KindChoice {
    fn row(&self) -> Div {
        h_flex()
            .gap_2()
            .items_center()
            .child(crate::assets::product_icon(self.0).size_4())
            .child(self.0.to_string())
    }
}

impl SearchableListItem for KindChoice {
    type Value = Product;

    fn title(&self) -> SharedString {
        self.0.to_string().into()
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(self.row().into_any_element())
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.row()
    }

    fn value(&self) -> &Product {
        &self.0
    }
}

fn index_of<T: PartialEq>(values: &[T], value: &T) -> Option<IndexPath> {
    values.iter().position(|v| v == value).map(IndexPath::new)
}

pub enum ManagerEvent {
    /// Connect with this configuration (password already resolved).
    Connect(ConnectionConfig),
    /// An open, unsaved connection (its workspace slot id) was saved as
    /// `config`: the open session now belongs to the saved connection.
    Adopted {
        adhoc: String,
        config: ConnectionConfig,
    },
    /// The person wants to import connections from another tool.
    ImportRequested,
}

enum Status {
    None,
    Busy(SharedString),
    Ok(SharedString),
    Warning(SharedString),
    Error(SharedString),
}

pub struct ConnectionManager {
    connections: Entity<Connections>,
    /// Id of the connection being edited; `None` for a new one.
    editing: Option<String>,
    url: Entity<InputState>,
    name: Entity<InputState>,
    group: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    database: Entity<InputState>,
    root_cert: Entity<InputState>,
    kind: Entity<SelectState<SearchableVec<KindChoice>>>,
    ssl_mode: Entity<SelectState<SearchableVec<Choice<SslMode>>>>,
    environment: Entity<SelectState<SearchableVec<Choice<Environment>>>>,
    remember_password: bool,
    read_only: bool,
    show_all_databases: bool,
    ssh_enabled: bool,
    ssh_host: Entity<InputState>,
    ssh_port: Entity<InputState>,
    ssh_user: Entity<InputState>,
    ssh_auth: Entity<SelectState<SearchableVec<Choice<SshAuth>>>>,
    /// SSH password or key passphrase.
    ssh_secret: Entity<InputState>,
    ssh_key_path: Entity<InputState>,
    /// `user@host:port, …` of the hosts to hop through before the SSH server.
    ssh_jumps: Entity<InputState>,
    /// The jump hosts the form was filled from: one that is still listed
    /// keeps its own settings when the form is saved.
    loaded_jumps: Vec<SshConfig>,
    /// Session limits, in seconds (blank = default, `0` = off).
    statement_timeout: Entity<InputState>,
    lock_timeout: Entity<InputState>,
    idle_tx_timeout: Entity<InputState>,
    /// Extra options of the loaded connection, kept as-is on save.
    options: std::collections::BTreeMap<String, String>,
    confirm_delete: bool,
    /// The "Open" dialog for a SQLite file is on screen.
    picking_file: bool,
    status: Status,
    /// Open connections that are not saved (opened from a URL): offered
    /// for saving under the list.
    unsaved: Vec<ConnectionConfig>,
    /// The unsaved connection (index into `unsaved`) the form was filled from.
    adopting: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ManagerEvent> for ConnectionManager {}

impl ConnectionManager {
    pub fn new(
        connections: Entity<Connections>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let kind = cx.new(|cx| {
            SelectState::new(
                Product::ALL
                    .iter()
                    .map(|p| KindChoice(*p))
                    .collect::<Vec<_>>(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
            .searchable(true)
        });
        let ssl_mode = cx.new(|cx| {
            SelectState::new(
                choices(&SslMode::ALL),
                index_of(&SslMode::ALL, &SslMode::default()),
                window,
                cx,
            )
            .searchable(true)
        });
        let environment = cx.new(|cx| {
            SelectState::new(
                choices(&Environment::ALL),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
            .searchable(true)
        });

        let ssh_auth = cx.new(|cx| {
            SelectState::new(choices(&SshAuth::ALL), Some(IndexPath::new(0)), window, cx)
                .searchable(true)
        });

        let subscriptions = vec![
            cx.subscribe_in(
                &ssh_auth,
                window,
                |this, _, event: &SelectEvent<SearchableVec<Choice<SshAuth>>>, window, cx| {
                    if let SelectEvent::Confirm(Some(_)) = event {
                        this.update_ssh_placeholder(window, cx);
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &kind,
                window,
                |this, _, event: &SelectEvent<SearchableVec<KindChoice>>, window, cx| {
                    if let SelectEvent::Confirm(Some(product)) = event {
                        this.on_product_changed(*product, window, cx);
                    }
                },
            ),
            cx.observe(&connections, |_, _, cx| cx.notify()),
        ];

        let mut this = Self {
            connections,
            editing: None,
            url: input(Product::Postgres.example_url(), window, cx),
            name: input("My database", window, cx),
            group: input("(none)", window, cx),
            host: input("localhost", window, cx),
            port: input("5432", window, cx),
            user: input("user", window, cx),
            password: cx.new(|cx| InputState::new(window, cx).masked(true)),
            database: input("database", window, cx),
            root_cert: input("system certificates", window, cx),
            kind,
            ssl_mode,
            environment,
            remember_password: true,
            read_only: false,
            show_all_databases: true,
            ssh_enabled: false,
            ssh_host: input("bastion.example.com", window, cx),
            ssh_port: input("22", window, cx),
            ssh_user: input("user", window, cx),
            ssh_auth,
            ssh_secret: cx.new(|cx| InputState::new(window, cx).masked(true)),
            ssh_key_path: input("~/.ssh/id_ed25519", window, cx),
            ssh_jumps: input("jump1.example.com, user@jump2:2222", window, cx),
            loaded_jumps: Vec::new(),
            statement_timeout: input("none", window, cx),
            lock_timeout: input("default", window, cx),
            idle_tx_timeout: input("default", window, cx),
            options: Default::default(),
            confirm_delete: false,
            picking_file: false,
            status: Status::None,
            unsaved: Vec::new(),
            adopting: None,
            _subscriptions: subscriptions,
        };
        this.load_form(&ConnectionConfig::new(DriverKind::Postgres), window, cx);
        this
    }

    /// Prepare the dialog: edit `id`, or the first saved connection, or a new one.
    pub fn show(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let id = id.or_else(|| {
            self.connections
                .read(cx)
                .list()
                .first()
                .map(|c| c.id.clone())
        });
        match id {
            Some(id) => self.edit(&id, window, cx),
            None => self.new_connection(window, cx),
        }
    }

    /// What was just saved for `id` is not in force in its open session.
    pub fn tell_pending(&mut self, id: &str, message: String, cx: &mut Context<Self>) {
        if self.editing.as_deref() == Some(id) {
            self.status = Status::Warning(message.into());
            cx.notify();
        }
    }

    /// The open connections that are not saved yet.
    pub fn set_unsaved(&mut self, unsaved: Vec<ConnectionConfig>, cx: &mut Context<Self>) {
        self.unsaved = unsaved;
        self.adopting = None;
        cx.notify();
    }

    /// Fill the form with an open, unsaved connection so it can be saved.
    fn save_unsaved(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut config) = self.unsaved.get(ix).cloned() else {
            return;
        };
        if config.name.trim().is_empty() {
            config.name = config.display_name();
        }
        self.editing = None;
        self.adopting = Some(ix);
        self.load_form(&config, window, cx);
        self.status = Status::Ok("Check the details, then press Save.".into());
        cx.notify();
    }

    pub fn set_status_error(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = Status::Error(message.into());
        cx.notify();
    }

    fn edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.connections.read(cx).get(id).cloned() else {
            return;
        };
        self.editing = Some(config.id.clone());
        self.adopting = None;
        self.load_form(&config, window, cx);
        self.status = Status::None;
        cx.notify();
    }

    fn new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.adopting = None;
        self.load_form(&ConnectionConfig::new(DriverKind::Postgres), window, cx);
        self.status = Status::None;
        cx.notify();
    }

    fn load_form(&mut self, c: &ConnectionConfig, window: &mut Window, cx: &mut Context<Self>) {
        let set = |input: &Entity<InputState>,
                   value: String,
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            input.update(cx, |s, cx| s.set_value(value, window, cx));
        };
        set(&self.url, String::new(), window, cx);
        set(&self.name, c.name.clone(), window, cx);
        set(&self.group, c.group.clone().unwrap_or_default(), window, cx);
        set(&self.host, c.host.clone(), window, cx);
        set(
            &self.port,
            c.port.map(|p| p.to_string()).unwrap_or_default(),
            window,
            cx,
        );
        set(&self.user, c.user.clone().unwrap_or_default(), window, cx);
        set(
            &self.password,
            c.password.clone().unwrap_or_default(),
            window,
            cx,
        );
        set(
            &self.database,
            c.database.clone().unwrap_or_default(),
            window,
            cx,
        );
        set(
            &self.root_cert,
            c.ssl_root_cert
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            window,
            cx,
        );
        self.kind.update(cx, |s, cx| {
            s.set_selected_index(index_of(&Product::ALL, &c.product()), window, cx)
        });
        self.ssl_mode.update(cx, |s, cx| {
            s.set_selected_index(index_of(&SslMode::ALL, &c.ssl_mode), window, cx)
        });
        self.environment.update(cx, |s, cx| {
            s.set_selected_index(index_of(&Environment::ALL, &c.environment), window, cx)
        });
        self.remember_password = c.remember_password || c.id.is_empty();
        self.read_only = c.read_only;
        self.show_all_databases = c.show_all_databases;
        self.ssh_enabled = c.ssh.is_some();
        let ssh = c.ssh.clone().unwrap_or_default();
        set(&self.ssh_host, ssh.host.clone(), window, cx);
        set(
            &self.ssh_port,
            if ssh.port == 22 {
                String::new()
            } else {
                ssh.port.to_string()
            },
            window,
            cx,
        );
        set(&self.ssh_user, ssh.user.clone(), window, cx);
        set(&self.ssh_jumps, ssh.jumps_text(), window, cx);
        self.loaded_jumps = ssh.jumps.clone();
        set(
            &self.ssh_secret,
            ssh.secret.clone().unwrap_or_default(),
            window,
            cx,
        );
        set(
            &self.ssh_key_path,
            ssh.key_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            window,
            cx,
        );
        self.ssh_auth.update(cx, |s, cx| {
            s.set_selected_index(index_of(&SshAuth::ALL, &ssh.auth), window, cx)
        });
        self.options = c.options.clone();
        for (input, key) in [
            (&self.statement_timeout, rowlens_core::OPT_STATEMENT_TIMEOUT),
            (&self.lock_timeout, rowlens_core::OPT_LOCK_TIMEOUT),
            (
                &self.idle_tx_timeout,
                rowlens_core::OPT_IDLE_IN_TRANSACTION_TIMEOUT,
            ),
        ] {
            set(
                input,
                c.option(key).unwrap_or_default().to_owned(),
                window,
                cx,
            );
        }
        self.confirm_delete = false;
        self.update_placeholders(
            c.product(),
            c.remember_password && !c.id.is_empty(),
            window,
            cx,
        );
    }

    fn update_placeholders(
        &mut self,
        product: Product,
        has_saved_password: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.url.update(cx, |s, cx| {
            s.set_placeholder(product.example_url(), window, cx)
        });
        let port = product
            .default_port()
            .map(|p| p.to_string())
            .unwrap_or_default();
        self.port
            .update(cx, |s, cx| s.set_placeholder(port, window, cx));
        self.database.update(cx, |s, cx| {
            s.set_placeholder(product.default_database(), window, cx)
        });
        self.user.update(cx, |s, cx| {
            s.set_placeholder(product.default_user().unwrap_or_default(), window, cx)
        });
        let pw = if has_saved_password {
            "•••••• (saved)"
        } else {
            ""
        };
        self.password
            .update(cx, |s, cx| s.set_placeholder(pw, window, cx));
        self.update_ssh_placeholder(window, cx);
    }

    fn selected_ssh_auth(&self, cx: &App) -> SshAuth {
        self.ssh_auth
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default()
    }

    fn update_ssh_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.editing.is_some() && self.remember_password;
        let text = match (self.selected_ssh_auth(cx), saved) {
            (SshAuth::Agent, _) => "",
            (_, true) => "•••••• (saved)",
            (SshAuth::Key, false) => "passphrase (if the key has one)",
            (SshAuth::Password, false) => "",
        };
        self.ssh_secret
            .update(cx, |s, cx| s.set_placeholder(text, window, cx));
    }

    /// The user picked another product: its ports and names become the
    /// placeholders, and its TLS policy the starting SSL mode (hosted
    /// services refuse plain connections).
    fn on_product_changed(
        &mut self,
        product: Product,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = product.kind();
        let has_saved = self.editing.is_some() && self.remember_password;
        self.update_placeholders(product, has_saved, window, cx);
        self.ssl_mode.update(cx, |s, cx| {
            s.set_selected_index(
                index_of(&SslMode::ALL, &product.default_ssl_mode()),
                window,
                cx,
            )
        });
        if kind.is_networked() && self.host.read(cx).value().is_empty() {
            self.host
                .update(cx, |s, cx| s.set_value("localhost", window, cx));
        }
        cx.notify();
    }

    fn selected_product(&self, cx: &App) -> Product {
        self.kind
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(Product::Postgres)
    }

    fn selected_kind(&self, cx: &App) -> DriverKind {
        self.selected_product(cx).kind()
    }

    /// Pick the SQLite file in the system's "Open" dialog.
    fn browse_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking_file {
            return;
        }
        self.picking_file = true;
        cx.notify();
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose SQLite database".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked_file(answer.await);
            this.update_in(cx, |this, window, cx| {
                this.picking_file = false;
                match picked {
                    // The form may show another connection by now.
                    Ok(Some(path)) if this.selected_kind(cx) == DriverKind::Sqlite => {
                        let path = path.display().to_string();
                        this.database
                            .update(cx, |s, cx| s.set_value(path, window, cx));
                    }
                    Ok(_) => {}
                    Err(message) => this.set_status_error(message.to_owned(), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fill the form from the URL field.
    fn apply_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url.read(cx).value();
        if url.trim().is_empty() {
            return;
        }
        match ConnectionConfig::from_url(&url) {
            Ok(mut parsed) => {
                let current = self.form_config(cx).ok();
                if let Some(current) = current {
                    parsed.id = current.id;
                    parsed.name = current.name;
                    parsed.group = current.group;
                    parsed.environment = current.environment;
                    parsed.read_only = current.read_only;
                }
                parsed.remember_password = self.remember_password;
                self.load_form(&parsed, window, cx);
                self.status = Status::Ok("Form filled from URL".into());
            }
            Err(e) => self.status = Status::Error(e.to_string().into()),
        }
        cx.notify();
    }

    /// Build a configuration from the form fields.
    fn form_config(&self, cx: &App) -> Result<ConnectionConfig, String> {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let opt = |s: String| (!s.is_empty()).then_some(s);

        let product = self.selected_product(cx);
        let kind = product.kind();
        let mut c = ConnectionConfig::for_product(product);
        c.id = self.editing.clone().unwrap_or_default();
        c.name = text(&self.name);
        c.group = opt(text(&self.group));
        c.host = if kind.is_networked() {
            text(&self.host)
        } else {
            String::new()
        };
        let port = text(&self.port);
        c.port = if port.is_empty() || !kind.is_networked() {
            None
        } else {
            Some(port.parse().map_err(|_| format!("invalid port `{port}`"))?)
        };
        c.user = opt(text(&self.user)).filter(|_| kind.is_networked());
        let password = self.password.read(cx).value().to_string();
        c.password = (!password.is_empty()).then_some(password);
        c.remember_password = self.remember_password && kind.is_networked();
        c.database = opt(text(&self.database));
        if kind == DriverKind::Sqlite {
            // SQLite takes `~` for a folder of that name.
            c.database = c
                .database
                .map(|p| expand_home(&p).to_string_lossy().into_owned());
        }
        c.ssl_mode = self
            .ssl_mode
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default();
        c.ssl_root_cert = opt(text(&self.root_cert)).map(PathBuf::from);
        c.environment = self
            .environment
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default();
        c.read_only = self.read_only;
        c.show_all_databases = self.show_all_databases;
        c.options = self.options.clone();
        for (input, key, what) in [
            (
                &self.statement_timeout,
                rowlens_core::OPT_STATEMENT_TIMEOUT,
                "Statement timeout",
            ),
            (
                &self.lock_timeout,
                rowlens_core::OPT_LOCK_TIMEOUT,
                "Lock timeout",
            ),
            (
                &self.idle_tx_timeout,
                rowlens_core::OPT_IDLE_IN_TRANSACTION_TIMEOUT,
                "Idle transaction timeout",
            ),
        ] {
            let value = text(input);
            if value.is_empty() {
                c.options.remove(key);
            } else {
                value
                    .parse::<u32>()
                    .map_err(|_| format!("{what}: enter whole seconds (0 = off)"))?;
                c.options.insert(key.to_owned(), value);
            }
        }
        if self.ssh_enabled && kind.is_networked() {
            let auth = self.selected_ssh_auth(cx);
            let port = text(&self.ssh_port);
            let secret = self.ssh_secret.read(cx).value().to_string();
            let mut ssh = SshConfig {
                host: text(&self.ssh_host),
                port: if port.is_empty() {
                    22
                } else {
                    port.parse()
                        .map_err(|_| format!("invalid SSH port `{port}`"))?
                },
                user: text(&self.ssh_user),
                auth,
                key_path: opt(text(&self.ssh_key_path))
                    .filter(|_| auth == SshAuth::Key)
                    .map(|p| expand_home(&p)),
                secret: (!secret.is_empty() && auth != SshAuth::Agent).then_some(secret),
                jumps: Vec::new(),
            };
            ssh.jumps = ssh
                .parse_jumps(&text(&self.ssh_jumps), &self.loaded_jumps)
                .map_err(|e| e.to_string())?;
            c.ssh = Some(ssh);
        }
        c.validate().map_err(|e| e.to_string())?;
        Ok(c)
    }

    fn save(&mut self, cx: &mut Context<Self>) -> Option<ConnectionConfig> {
        let config = match self.form_config(cx) {
            Ok(c) => c,
            Err(e) => {
                self.status = Status::Error(e.into());
                cx.notify();
                return None;
            }
        };
        let result = self
            .connections
            .update(cx, |c, cx| c.save(config.clone(), cx));
        match result {
            Ok(id) => {
                self.editing = Some(id.clone());
                self.status = Status::Ok(format!("Saved “{}”", config.display_name()).into());
                let saved = ConnectionConfig { id, ..config };
                if let Some(ix) = self.adopting.take()
                    && ix < self.unsaved.len()
                {
                    let adhoc = crate::slots::slot_id(&self.unsaved.remove(ix));
                    cx.emit(ManagerEvent::Adopted {
                        adhoc,
                        config: saved.clone(),
                    });
                }
                cx.notify();
                Some(saved)
            }
            Err(e) => {
                self.status = Status::Error(e.into());
                cx.notify();
                None
            }
        }
    }

    fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = match self.form_config(cx) {
            Ok(c) => c,
            Err(e) => return self.set_status_error(e, cx),
        };
        self.status = Status::Busy(format!("Connecting to {}…", config.display_target()).into());
        cx.notify();
        let secrets = self.connections.read(cx).secrets();
        let trust = crate::settings::settings(cx).ssh.trust_new_hosts;
        cx.spawn_in(window, async move |this, cx| {
            let started = Instant::now();
            let result = match connections::resolve_password(config, secrets).await {
                Ok(config) => Source::establish(config, trust).await,
                Err(e) => Err(e),
            };
            this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(ok) => {
                        let via = ok
                            .source
                            .ssh_label()
                            .map(|s| format!(" via SSH {s}"))
                            .unwrap_or_default();
                        let new_key = ok
                            .new_host_key
                            .map(|k| format!(" — new SSH host key {k} remembered"))
                            .unwrap_or_default();
                        Status::Ok(
                            format!(
                                "Connected{via}: {} ({} ms){new_key}",
                                ok.version,
                                started.elapsed().as_millis()
                            )
                            .into(),
                        )
                    }
                    Err(e) => Status::Error(e.to_string().into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.save(cx) else { return };
        let typed_password = self.password.read(cx).value().to_string();
        let secrets = self.connections.read(cx).secrets();
        cx.spawn_in(window, async move |this, cx| {
            // `save` returns the form config, typed secrets included.
            let config = ConnectionConfig {
                password: (!typed_password.is_empty()).then_some(typed_password),
                ..config
            };
            let resolved = connections::resolve_password(config, secrets).await;
            this.update(cx, |this, cx| match resolved {
                Ok(config) => cx.emit(ManagerEvent::Connect(config)),
                Err(e) => this.set_status_error(e.to_string(), cx),
            })
            .ok();
        })
        .detach();
    }

    fn duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing.clone() else {
            return;
        };
        match self.connections.update(cx, |c, cx| c.duplicate(&id, cx)) {
            Ok(Some(new_id)) => self.edit(&new_id, window, cx),
            Ok(None) => {}
            Err(e) => self.set_status_error(e, cx),
        }
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing.clone() else {
            return;
        };
        if !self.confirm_delete {
            self.confirm_delete = true;
            let open = cx
                .try_global::<crate::updater::OpenTransactions>()
                .map(|g| g.0.clone())
                .map(|f| f(Some(&id), cx))
                .unwrap_or_default();
            let msg = if open.is_empty() {
                "Click Delete again to remove this connection.".to_string()
            } else {
                let titles: Vec<&str> = open.iter().map(|t| t.as_ref()).collect();
                format!(
                    "{} hold an open transaction on this connection. Deleting it rolls the changes back. Click Delete again to continue.",
                    titles.join(", ")
                )
            };
            self.status = Status::Error(msg.into());
            cx.notify();
            return;
        }
        match self.connections.update(cx, |c, cx| c.remove(&id, cx)) {
            Ok(()) => self.show(None, window, cx),
            Err(e) => self.set_status_error(e, cx),
        }
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let connections = self.connections.read(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut current_group: Option<String> = None;
        for (ix, c) in connections.list().into_iter().enumerate() {
            let group = c.group.clone().unwrap_or_default();
            if current_group.as_ref() != Some(&group) {
                if !group.is_empty() {
                    rows.push(
                        div()
                            .px_2()
                            .pt_2()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(group.to_uppercase())
                            .into_any_element(),
                    );
                }
                current_group = Some(group);
            }
            let selected = self.editing.as_deref() == Some(c.id.as_str());
            let id = c.id.clone();
            rows.push(
                h_flex()
                    .id(("conn", ix))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |this| this.bg(cx.theme().accent))
                    .hover(|this| this.bg(cx.theme().accent.opacity(0.6)))
                    .child(crate::assets::config_icon(c).size_4().flex_shrink_0())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(c.display_name()))
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} · {}", c.product(), c.display_target())),
                            ),
                    )
                    .children(environment_tag(c.environment, cx))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.edit(&id, window, cx)))
                    .into_any_element(),
            );
        }

        v_flex()
            .w(px(240.))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_1()
                    .p_2()
                    .child(
                        Button::new("new")
                            .cursor_pointer()
                            .small()
                            .icon(IconName::Plus)
                            .label("New")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.new_connection(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("import")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(crate::icons::BROWSE)
                            .label("Import…")
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(ManagerEvent::ImportRequested)),
                            ),
                    )
                    .child(
                        Button::new("duplicate")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .tooltip("Duplicate this connection")
                            .disabled(self.editing.is_none())
                            .pointer_if(!(self.editing.is_none()))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.duplicate(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("delete")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(IconName::Trash)
                            .tooltip("Delete this connection")
                            .disabled(self.editing.is_none())
                            .pointer_if(!(self.editing.is_none()))
                            .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                    ),
            )
            .child(
                v_flex()
                    .id("connection-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_1()
                    .gap_0p5()
                    .when(rows.is_empty(), |this| {
                        this.child(
                            div()
                                .p_2()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    "No saved connections yet. Fill in the form and press Save.",
                                ),
                        )
                    })
                    .children(rows)
                    .when(!self.unsaved.is_empty(), |this| {
                        let muted = cx.theme().muted_foreground;
                        this.child(
                            div()
                                .px_2()
                                .pt_3()
                                .text_xs()
                                .text_color(muted)
                                .child("OPEN BUT NOT SAVED"),
                        )
                        .children(self.unsaved.iter().enumerate().map(|(ix, c)| {
                            h_flex()
                                .gap_1()
                                .px_2()
                                .items_center()
                                .child(
                                    div()
                                        .id(("unsaved-name", ix))
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .child(c.display_name())
                                        .tooltip({
                                            let target = c.display_target();
                                            move |window, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    target.clone(),
                                                )
                                                .build(window, cx)
                                            }
                                        }),
                                )
                                .child(
                                    Button::new(("save-unsaved", ix))
                                        .cursor_pointer()
                                        .small()
                                        .ghost()
                                        .icon(IconName::Plus)
                                        .label("Save")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.save_unsaved(ix, window, cx)
                                        })),
                                )
                        }))
                    }),
            )
    }

    fn render_form(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.selected_kind(cx);
        let networked = kind.is_networked();
        let muted = cx.theme().muted_foreground;
        let field = |label: &'static str, control: AnyElement| {
            h_flex()
                .gap_3()
                .child(
                    div()
                        .w(px(130.))
                        .flex_shrink_0()
                        .text_sm()
                        .text_color(muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(control))
        };

        v_flex()
            .id("connection-form")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_4()
            .gap_2()
            .child(field(
                "URL",
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.url).id("connection-url").small()),
                    )
                    .child(
                        Button::new("apply-url")
                            .cursor_pointer()
                            .small()
                            .icon(crate::icons::IMPORT)
                            .label("Fill form")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.apply_url(window, cx)),
                            ),
                    )
                    .into_any_element(),
            ))
            .child(div().h_px().my_1().bg(cx.theme().border))
            .child(field(
                "Name",
                Input::new(&self.name).small().into_any_element(),
            ))
            .child(field(
                "Type",
                v_flex()
                    .gap_1()
                    .child(crate::pick::select(&self.kind).id("connection-type"))
                    .children(self.selected_product(cx).hint().map(|hint| {
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(hint)
                            .into_any_element()
                    }))
                    .into_any_element(),
            ))
            .when(networked, |this| {
                this.child(field(
                    "Host / Port",
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&self.host).small()))
                        .child(div().w(px(90.)).child(Input::new(&self.port).small()))
                        .into_any_element(),
                ))
                .child(field(
                    "User",
                    Input::new(&self.user).small().into_any_element(),
                ))
                .child(field(
                    "Password",
                    v_flex()
                        .gap_1()
                        .child(Input::new(&self.password).small())
                        .child(
                            Checkbox::new("remember")
                                .cursor_pointer()
                                .small()
                                .label("Remember password on this computer")
                                .checked(self.remember_password)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.remember_password = *checked;
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                ))
            })
            .child(field(
                match kind {
                    DriverKind::Redis => "Database no.",
                    _ if networked => "Database",
                    _ => "File",
                },
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.database).id("connection-database").small()),
                    )
                    .when(kind == DriverKind::Sqlite, |this| {
                        this.child(
                            Button::new("browse-database")
                                .flex_shrink_0()
                                .small()
                                .icon(crate::icons::BROWSE)
                                .label("Browse…")
                                .disabled(self.picking_file)
                                .pointer_if(!self.picking_file)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse_database(window, cx)
                                })),
                        )
                    })
                    .into_any_element(),
            ))
            .when(kind == DriverKind::Postgres, |this| {
                this.child(field(
                    "",
                    Checkbox::new("show-all-databases")
                        .cursor_pointer()
                        .small()
                        .label("Show all databases (the one above is opened first)")
                        .checked(self.show_all_databases)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.show_all_databases = *checked;
                            cx.notify();
                        }))
                        .into_any_element(),
                ))
            })
            .when(networked, |this| {
                this.child(field(
                    "SSL mode",
                    crate::pick::select(&self.ssl_mode).into_any_element(),
                ))
                .child(field(
                    "CA certificate",
                    Input::new(&self.root_cert).small().into_any_element(),
                ))
                .child(div().h_px().my_1().bg(cx.theme().border))
                .child(field(
                    "SSH tunnel",
                    Checkbox::new("ssh-enabled")
                        .cursor_pointer()
                        .small()
                        .label("Connect through an SSH server")
                        .checked(self.ssh_enabled)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.ssh_enabled = *checked;
                            cx.notify();
                        }))
                        .into_any_element(),
                ))
                .when(self.ssh_enabled, |this| {
                    let auth = self.selected_ssh_auth(cx);
                    this.child(field(
                        "SSH host / port",
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.ssh_host).small()))
                            .child(div().w(px(90.)).child(Input::new(&self.ssh_port).small()))
                            .into_any_element(),
                    ))
                    .child(field(
                        "SSH user",
                        Input::new(&self.ssh_user).small().into_any_element(),
                    ))
                    .child(field(
                        "SSH auth",
                        crate::pick::select(&self.ssh_auth).into_any_element(),
                    ))
                    .when(auth == SshAuth::Key, |this| {
                        this.child(field(
                            "Key file",
                            Input::new(&self.ssh_key_path).small().into_any_element(),
                        ))
                    })
                    .when(auth != SshAuth::Agent, |this| {
                        this.child(field(
                            if auth == SshAuth::Key {
                                "Passphrase"
                            } else {
                                "SSH password"
                            },
                            Input::new(&self.ssh_secret).small().into_any_element(),
                        ))
                    })
                    .child(field(
                        "Jump hosts",
                        Input::new(&self.ssh_jumps).small().into_any_element(),
                    ))
                    .child(field(
                        "",
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(
                                "Host and port above are as seen from the SSH server. \
                                 Jump hosts (optional, `[user@]host[:port]`, comma separated) \
                                 are passed through in order before the SSH server and sign in \
                                 the same way. New host keys are trusted on first use and \
                                 remembered.",
                            )
                            .into_any_element(),
                    ))
                })
            })
            .child(div().h_px().my_1().bg(cx.theme().border))
            .child(field(
                "Environment",
                crate::pick::select(&self.environment).into_any_element(),
            ))
            .child(field(
                "Group",
                Input::new(&self.group).small().into_any_element(),
            ))
            .child(field(
                "",
                Checkbox::new("read-only")
                    .cursor_pointer()
                    .small()
                    .label("Read-only (reject writes)")
                    .checked(self.read_only)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.read_only = *checked;
                        cx.notify();
                    }))
                    .into_any_element(),
            ))
            // Only the limits the driver applies.
            .when(kind.is_networked() && kind.is_sql(), |this| {
                let seconds = |input: &Entity<InputState>| {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().w(px(140.)).child(Input::new(input).small()))
                        .child(div().text_xs().text_color(muted).child("seconds"))
                        .into_any_element()
                };
                this.when(kind != DriverKind::SqlServer, |this| {
                    this.child(field("Query timeout", seconds(&self.statement_timeout)))
                })
                .child(field("Lock timeout", seconds(&self.lock_timeout)))
                .when(kind == DriverKind::Postgres, |this| {
                    this.child(field("Idle tx timeout", seconds(&self.idle_tx_timeout)))
                })
                .child(field(
                    "",
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            "Server-side limits for every session. Blank uses the default \
                                 (Production: lock 10 s, idle transaction 15 min); 0 turns a \
                                 limit off. The lock timeout stops an ALTER from queuing behind \
                                 a lock and stalling the application.",
                        )
                        .into_any_element(),
                ))
            })
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = matches!(self.status, Status::Busy(_));
        let (text, color) = match &self.status {
            Status::None => (SharedString::default(), cx.theme().muted_foreground),
            Status::Busy(t) => (t.clone(), cx.theme().muted_foreground),
            Status::Ok(t) => (t.clone(), cx.theme().success),
            Status::Warning(t) => (t.clone(), cx.theme().warning),
            Status::Error(t) => (t.clone(), cx.theme().danger),
        };
        h_flex()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(color)
                    .child(text),
            )
            .child(
                Button::new("test")
                    .cursor_pointer()
                    .small()
                    .icon(crate::icons::TEST_CONNECTION)
                    .label("Test Connection")
                    .disabled(busy)
                    .pointer_if(!busy)
                    .on_click(cx.listener(|this, _, window, cx| this.test(window, cx))),
            )
            .child(
                Button::new("save")
                    .cursor_pointer()
                    .small()
                    .icon(crate::icons::SAVE)
                    .label("Save")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save(cx);
                    })),
            )
            .child(
                Button::new("connect")
                    .cursor_pointer()
                    .small()
                    .primary()
                    .icon(crate::icons::CONNECT)
                    .label("Save & Connect")
                    .disabled(busy)
                    .pointer_if(!busy)
                    .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
            )
    }
}

impl Render for ConnectionManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let load_error = self.connections.read(cx).load_error.clone();
        // Leave room for the dialog's margins and title, so the action row
        // stays on screen in a small window.
        let height = (window.viewport_size().height - px(180.)).clamp(px(320.), px(620.));
        v_flex()
            .w_full()
            .h(height)
            .when_some(load_error, |this, e| {
                this.child(
                    div()
                        .px_4()
                        .py_2()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(format!("Saved connections could not be loaded: {e}")),
                )
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_list(cx))
                    .child(self.render_form(cx)),
            )
            .child(self.render_footer(cx))
    }
}

/// `~/x` → `$HOME/x`.
fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// What the "Open" dialog answered: a file, or nothing when it was closed.
/// The error is the sentence for the status line.
fn picked_file<E: std::fmt::Display, C: std::fmt::Display>(
    answer: Result<Result<Option<Vec<PathBuf>>, E>, C>,
) -> Result<Option<PathBuf>, &'static str> {
    let error = match answer {
        Ok(Ok(paths)) => return Ok(paths.and_then(|p| p.into_iter().next())),
        Ok(Err(e)) => e.to_string(),
        Err(e) => e.to_string(),
    };
    tracing::warn!("cannot open the file dialog: {error}");
    Err("The file dialog could not be opened. Type the path instead.")
}

#[cfg(test)]
#[path = "connection_ui_tests.rs"]
mod ui_tests;

#[cfg(test)]
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::component::input::InputState;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, WindowOptions};
    use rowlens_core::{ConnectionConfig, SshAuth, SshConfig};

    use super::ConnectionManager;
    use crate::connections::Connections;

    fn set(
        input: &Entity<InputState>,
        value: &str,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) {
        input.update(cx, |s, cx| s.set_value(value.to_owned(), window, cx));
    }

    fn open(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<ConnectionManager>) {
        crate::test_support::isolate_config_dir();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let (window, view) =
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let connections = cx.new(|_| Connections::load());
                    cx.new(|cx| ConnectionManager::new(connections, window, cx))
                })
                .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        })
    }

    fn with_jumps(jumps: Vec<SshConfig>) -> ConnectionConfig {
        let mut c = ConnectionConfig::from_url("postgres://u@db.internal/app").unwrap();
        c.ssh = Some(SshConfig {
            host: "bastion".into(),
            user: "deploy".into(),
            auth: SshAuth::Agent,
            jumps,
            ..SshConfig::default()
        });
        c
    }

    #[test]
    fn a_failed_file_dialog_is_not_a_cancel() {
        use super::picked_file;
        type Answer = Result<Result<Option<Vec<std::path::PathBuf>>, String>, String>;

        let one: Answer = Ok(Ok(Some(vec!["/tmp/a b.db".into()])));
        assert_eq!(picked_file(one), Ok(Some("/tmp/a b.db".into())));
        let closed: Answer = Ok(Ok(None));
        assert_eq!(picked_file(closed), Ok(None));

        let message = "The file dialog could not be opened. Type the path instead.";
        let failed: Answer = Ok(Err("portal: org.freedesktop.portal.Desktop".into()));
        assert_eq!(picked_file(failed), Err(message));
        // The platform dropped the request without an answer.
        let dropped: Answer = Err("oneshot canceled".into());
        assert_eq!(picked_file(dropped), Err(message));
    }

    #[gpui_kit::test]
    fn jump_hosts_survive_the_form_and_new_ones_follow_the_bastion(cx: &mut TestAppContext) {
        let (handle, manager) = open(cx);
        cx.update_window(handle.into(), |_, window, cx| {
            // One hop with settings of its own (as if edited in the file).
            let own = SshConfig {
                host: "gate".into(),
                user: "deploy".into(),
                auth: SshAuth::Password,
                ..SshConfig::default()
            };
            let saved = with_jumps(vec![own.clone()]);
            manager.update(cx, |m, cx| m.load_form(&saved, window, cx));
            let form = manager.read(cx).form_config(cx).unwrap();
            assert_eq!(
                form.ssh.unwrap().jumps,
                std::slice::from_ref(&own),
                "unchanged by the form"
            );

            // Add a second hop in the text box; the first keeps its settings.
            let jumps = manager.read(cx).ssh_jumps.clone();
            set(&jumps, "gate, edge@e2:2200", window, cx);
            let ssh = manager.read(cx).form_config(cx).unwrap().ssh.unwrap();
            assert_eq!(ssh.jumps[0], own);
            let new = &ssh.jumps[1];
            assert_eq!(
                (new.user.as_str(), new.host.as_str(), new.port, new.auth),
                ("edge", "e2", 2200, SshAuth::Agent),
                "a new hop signs in like the bastion"
            );

            // Clearing the box removes every hop.
            set(&jumps, "", window, cx);
            assert!(
                manager
                    .read(cx)
                    .form_config(cx)
                    .unwrap()
                    .ssh
                    .unwrap()
                    .jumps
                    .is_empty()
            );

            // A typo is reported, not saved.
            set(&jumps, "edge@", window, cx);
            let err = manager.read(cx).form_config(cx).unwrap_err();
            assert!(err.contains("edge@"), "{err}");
        })
        .unwrap();
    }
}
