use core::net::SocketAddr;
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::{Error, Product, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriverKind {
    Postgres,
    MySql,
    Sqlite,
    SqlServer,
    MongoDb,
    Redis,
}

impl DriverKind {
    pub const ALL: [DriverKind; 6] = [
        DriverKind::Postgres,
        DriverKind::MySql,
        DriverKind::Sqlite,
        DriverKind::SqlServer,
        DriverKind::MongoDb,
        DriverKind::Redis,
    ];

    /// Whether statements are SQL. MongoDB takes JSON command documents and
    /// Redis takes commands (`GET key`); the SQL-only tools (formatter, query
    /// builder, ER diagram, table designer, compare, EXPLAIN) do not apply.
    pub fn is_sql(self) -> bool {
        !matches!(self, DriverKind::MongoDb | DriverKind::Redis)
    }

    pub fn default_port(self) -> Option<u16> {
        match self {
            DriverKind::Postgres => Some(5432),
            DriverKind::MySql => Some(3306),
            DriverKind::Sqlite => None,
            DriverKind::SqlServer => Some(1433),
            DriverKind::MongoDb => Some(27017),
            DriverKind::Redis => Some(6379),
        }
    }

    /// Whether each database of the server has its own catalog and needs its
    /// own session (PostgreSQL, SQL Server, MongoDB, Redis), unlike MySQL where
    /// a database is just a schema of one session.
    pub fn per_database_sessions(self) -> bool {
        !matches!(self, DriverKind::MySql | DriverKind::Sqlite)
    }

    /// Whether this backend talks to a server over the network.
    pub fn is_networked(self) -> bool {
        self != DriverKind::Sqlite
    }

    pub fn url_scheme(self) -> &'static str {
        match self {
            DriverKind::Postgres => "postgres",
            DriverKind::MySql => "mysql",
            DriverKind::Sqlite => "sqlite",
            DriverKind::SqlServer => "sqlserver",
            DriverKind::MongoDb => "mongodb",
            DriverKind::Redis => "redis",
        }
    }
}

impl fmt::Display for DriverKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DriverKind::Postgres => "PostgreSQL",
            DriverKind::MySql => "MySQL / MariaDB",
            DriverKind::Sqlite => "SQLite",
            DriverKind::SqlServer => "SQL Server",
            DriverKind::MongoDb => "MongoDB",
            DriverKind::Redis => "Redis",
        })
    }
}

/// TLS policy, modelled on libpq's `sslmode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SslMode {
    /// Never use TLS.
    Disable,
    /// Use TLS when the server supports it, without verifying the certificate.
    #[default]
    Prefer,
    /// Require TLS, without verifying the certificate.
    Require,
    /// Require TLS and a certificate signed by a trusted CA (any host name).
    VerifyCa,
    /// Require TLS, a trusted certificate, and a matching host name.
    VerifyFull,
}

impl SslMode {
    pub const ALL: [SslMode; 5] = [
        SslMode::Disable,
        SslMode::Prefer,
        SslMode::Require,
        SslMode::VerifyCa,
        SslMode::VerifyFull,
    ];

    /// Parse libpq (`verify-full`) or MySQL (`VERIFY_IDENTITY`) spellings.
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().replace('_', "-").as_str() {
            "disable" | "disabled" | "false" | "0" => Some(SslMode::Disable),
            "allow" | "prefer" | "preferred" => Some(SslMode::Prefer),
            "require" | "required" | "true" | "1" => Some(SslMode::Require),
            "verify-ca" => Some(SslMode::VerifyCa),
            "verify-full" | "verify-identity" => Some(SslMode::VerifyFull),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SslMode::Disable => "disable",
            SslMode::Prefer => "prefer",
            SslMode::Require => "require",
            SslMode::VerifyCa => "verify-ca",
            SslMode::VerifyFull => "verify-full",
        }
    }

    pub fn verifies_certificate(self) -> bool {
        matches!(self, SslMode::VerifyCa | SslMode::VerifyFull)
    }
}

impl fmt::Display for SslMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which kind of environment a connection points at. Shown as a color so a
/// production database is never mistaken for a local one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    #[default]
    None,
    Development,
    Staging,
    Production,
}

impl Environment {
    pub const ALL: [Environment; 4] = [
        Environment::None,
        Environment::Development,
        Environment::Staging,
        Environment::Production,
    ];
}

impl fmt::Display for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Environment::None => "None",
            Environment::Development => "Development",
            Environment::Staging => "Staging",
            Environment::Production => "Production",
        })
    }
}

/// How to authenticate to an SSH server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SshAuth {
    /// Keys held by the running SSH agent (`SSH_AUTH_SOCK`).
    #[default]
    Agent,
    Password,
    /// A private key file, optionally protected by a passphrase.
    Key,
}

impl SshAuth {
    pub const ALL: [SshAuth; 3] = [SshAuth::Agent, SshAuth::Password, SshAuth::Key];
}

impl fmt::Display for SshAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SshAuth::Agent => "SSH agent",
            SshAuth::Password => "Password",
            SshAuth::Key => "Key file",
        })
    }
}

/// Reach the database through an SSH server (local port forwarding).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    /// Private key file, for [`SshAuth::Key`].
    pub key_path: Option<PathBuf>,
    /// The password, or the key passphrase. Never serialized; remembered in
    /// the keychain together with the database password.
    #[serde(skip)]
    pub secret: Option<String>,
    /// Hosts to hop through before `host`, in connection order (OpenSSH's
    /// `ProxyJump a,b`): the first is reached directly, each next one
    /// through the one before, and `host` through the last. Only used on the
    /// outermost config; a jump host's own `jumps` are ignored.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub jumps: Vec<SshConfig>,
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 22,
            user: String::new(),
            auth: SshAuth::default(),
            key_path: None,
            secret: None,
            jumps: Vec::new(),
        }
    }
}

impl SshConfig {
    /// `user@host:port`.
    pub fn display_target(&self) -> String {
        let mut s = format!("{}@{}", self.user, self.host);
        if self.port != 22 {
            s.push_str(&format!(":{}", self.port));
        }
        s
    }

    /// The whole route, `a@jump1 → b@jump2 → c@bastion`.
    pub fn display_chain(&self) -> String {
        let mut parts: Vec<String> = self.jumps.iter().map(Self::display_target).collect();
        parts.push(self.display_target());
        parts.join(" → ")
    }

    /// The hosts to connect to, in order, with `self` last. A jump host that
    /// signs in the same way as `self` and has no secret of its own uses
    /// `self`'s: one password for the whole route, or the passphrase of a key
    /// when both hosts use that same key file.
    pub fn route(&self) -> Vec<SshConfig> {
        let mut hops: Vec<SshConfig> = self
            .jumps
            .iter()
            .map(|jump| {
                let mut hop = jump.clone();
                hop.jumps.clear();
                let same_key = hop.auth != SshAuth::Key || hop.key_path == self.key_path;
                if hop.secret.is_none() && hop.auth == self.auth && same_key {
                    hop.secret = self.secret.clone();
                }
                hop
            })
            .collect();
        let mut last = self.clone();
        last.jumps.clear();
        hops.push(last);
        hops
    }

    /// Parse the jump hosts typed as `[user@]host[:port], …` (commas, spaces
    /// or new lines between them; `[::1]:22` for IPv6). A host that is
    /// already in `existing` (same user, host and port) keeps its settings;
    /// a new one signs in like `self`, with `self`'s user when none is given.
    pub fn parse_jumps(&self, text: &str, existing: &[SshConfig]) -> Result<Vec<SshConfig>> {
        let mut hops = Vec::new();
        for spec in text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
        {
            let (user, host_port) = match spec.rsplit_once('@') {
                Some((user, rest)) if !user.is_empty() => (user.to_owned(), rest),
                Some(_) => return Err(Error::Config(format!("jump host `{spec}` has no user"))),
                None => (self.user.clone(), spec),
            };
            let (host, port) = split_host_port(host_port)
                .ok_or_else(|| Error::Config(format!("jump host `{spec}` is not host[:port]")))?;
            let known = existing
                .iter()
                .find(|j| j.host == host && j.port == port && j.user == user);
            hops.push(match known {
                Some(known) => known.clone(),
                None => SshConfig {
                    host,
                    port,
                    user,
                    auth: self.auth,
                    key_path: self.key_path.clone(),
                    ..SshConfig::default()
                },
            });
        }
        Ok(hops)
    }

    /// The jump hosts as [`SshConfig::parse_jumps`] reads them.
    pub fn jumps_text(&self) -> String {
        self.jumps
            .iter()
            .map(Self::display_target)
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn validate(&self) -> Result<()> {
        for jump in &self.jumps {
            jump.validate()
                .map_err(|e| Error::Config(format!("jump host {}: {e}", jump.display_target())))?;
        }
        if self.host.trim().is_empty() {
            return Err(Error::Config("SSH host is required".into()));
        }
        if self.user.trim().is_empty() {
            return Err(Error::Config("SSH user is required".into()));
        }
        if self.auth == SshAuth::Key {
            match &self.key_path {
                None => return Err(Error::Config("SSH key file is required".into())),
                Some(p) if !p.exists() => {
                    return Err(Error::Config(format!(
                        "SSH key file not found: {}",
                        p.display()
                    )));
                }
                Some(_) => {}
            }
        }
        Ok(())
    }
}

impl fmt::Debug for SshConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("auth", &self.auth)
            .field("key_path", &self.key_path)
            .field("secret", &self.secret.as_ref().map(|_| "***"))
            .field("jumps", &self.jumps)
            .finish()
    }
}

/// `host` or `host:port` (`[::1]` and `[::1]:2222` for IPv6), port 22 by default.
fn split_host_port(text: &str) -> Option<(String, u16)> {
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if after.is_empty() => 22,
            None => return None,
        };
        return (!host.is_empty()).then(|| (host.to_owned(), port));
    }
    match text.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => {
            (!host.is_empty()).then(|| Some((host.to_owned(), port.parse().ok()?)))?
        }
        Some(_) => None, // a bare IPv6 address needs brackets
        None => (!text.is_empty()).then(|| (text.to_owned(), 22)),
    }
}

/// `options` key: statement timeout in seconds.
pub const OPT_STATEMENT_TIMEOUT: &str = "statement_timeout";
/// `options` key: how long a statement waits for a lock, in seconds.
pub const OPT_LOCK_TIMEOUT: &str = "lock_timeout";
/// `options` key: how long a session may sit idle inside an open
/// transaction before the server ends it, in seconds (PostgreSQL).
pub const OPT_IDLE_IN_TRANSACTION_TIMEOUT: &str = "idle_in_transaction_timeout";

/// Effective server-side limits of a session (`None` = no limit).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionTimeouts {
    pub statement_secs: Option<u32>,
    pub lock_secs: Option<u32>,
    pub idle_in_transaction_secs: Option<u32>,
}

/// Everything needed to open a connection, plus how to present it.
///
/// The password is never serialized: it lives in memory, and the connection
/// manager persists it in the OS keychain when `remember_password` is set.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionConfig {
    pub id: String,
    pub name: String,
    pub kind: DriverKind,
    /// Which product behind `kind` this is (CockroachDB, Neon, TiDB...).
    /// Absent in connections saved before products existed: read it through
    /// [`ConnectionConfig::product`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<Product>,
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
    #[serde(skip)]
    pub password: Option<String>,
    pub remember_password: bool,
    /// Database name, or the file path for SQLite.
    pub database: Option<String>,
    pub ssl_mode: SslMode,
    /// PEM file with the CA certificate(s) to trust instead of the system roots.
    pub ssl_root_cert: Option<PathBuf>,
    pub environment: Environment,
    /// Folder shown in the connection list.
    pub group: Option<String>,
    /// Open sessions in read-only mode where the database supports it.
    pub read_only: bool,
    /// Extra driver options (e.g. `application_name`, `connect_timeout`).
    pub options: BTreeMap<String, String>,
    /// Show every database of the server in the explorer, not only
    /// `database` (PostgreSQL, where each database needs its own session).
    pub show_all_databases: bool,
    /// Connect through an SSH tunnel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshConfig>,
    /// Connect to this socket instead of `host:port`, still using `host` for
    /// TLS verification. Set at runtime when going through a tunnel.
    #[serde(skip)]
    pub socket_override: Option<SocketAddr>,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self::new(DriverKind::Postgres)
    }
}

impl ConnectionConfig {
    pub fn new(kind: DriverKind) -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind,
            product: None,
            host: if kind.is_networked() {
                "localhost".into()
            } else {
                String::new()
            },
            port: None,
            user: None,
            password: None,
            remember_password: false,
            database: None,
            ssl_mode: SslMode::default(),
            ssl_root_cert: None,
            environment: Environment::None,
            group: None,
            read_only: false,
            options: BTreeMap::new(),
            show_all_databases: true,
            ssh: None,
            socket_override: None,
        }
    }

    /// A new connection to `product`, with that product's TLS policy.
    pub fn for_product(product: Product) -> Self {
        let mut c = Self::new(product.kind());
        c.product = Some(product);
        c.ssl_mode = product.default_ssl_mode();
        c
    }

    /// The product this connection points at. A product that does not
    /// belong to `kind` (a hand-edited file) counts as the plain driver.
    pub fn product(&self) -> Product {
        self.product
            .filter(|p| p.kind() == self.kind)
            .unwrap_or_else(|| Product::plain(self.kind))
    }

    /// Parse a connection URL such as `postgres://user:pass@host:5432/db?sslmode=disable`.
    pub fn from_url(input: &str) -> Result<Self> {
        let url = Url::parse(input.trim()).map_err(|e| Error::Config(format!("bad URL: {e}")))?;
        let product = Product::from_scheme(url.scheme())
            .ok_or_else(|| Error::Config(format!("unknown database type `{}`", url.scheme())))?;
        let kind = product.kind();

        let decode = |s: &str| {
            url::form_urlencoded::parse(format!("x={s}").as_bytes())
                .next()
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        };
        let non_empty = |s: String| (!s.is_empty()).then_some(s);

        let mut config = Self::for_product(product);
        if kind == DriverKind::Sqlite {
            // sqlite:///abs/path.db  or  sqlite://relative.db
            let path = format!("{}{}", url.host_str().unwrap_or(""), url.path());
            config.database = non_empty(decode(&path));
        } else {
            config.host = url
                .host_str()
                .ok_or_else(|| Error::Config("missing host".into()))?
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_string();
            config.database = non_empty(decode(url.path().trim_start_matches('/')));
        }
        config.port = url.port();
        config.user = non_empty(decode(url.username()));
        config.password = url.password().map(decode);

        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "sslmode" | "ssl-mode" | "ssl_mode" => {
                    config.ssl_mode = SslMode::parse(&value)
                        .ok_or_else(|| Error::Config(format!("unknown sslmode `{value}`")))?;
                }
                "sslrootcert" | "ssl-ca" => {
                    config.ssl_root_cert = Some(PathBuf::from(value.as_ref()))
                }
                _ => {
                    config.options.insert(key.into_owned(), value.into_owned());
                }
            }
        }
        Ok(config)
    }

    /// Build a URL for this connection. The password is never included.
    pub fn to_url(&self) -> String {
        let scheme = self.product().url_scheme();
        if self.kind == DriverKind::Sqlite {
            return format!("{scheme}://{}", self.database.as_deref().unwrap_or(""));
        }
        let mut url = Url::parse(&format!("{scheme}://placeholder")).expect("static URL");
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let _ = url.set_host(Some(&host));
        let _ = url.set_port(self.port);
        if let Some(user) = &self.user {
            let _ = url.set_username(user);
        }
        url.set_path(self.database.as_deref().unwrap_or(""));
        {
            let mut q = url.query_pairs_mut();
            if self.ssl_mode != self.product().default_ssl_mode() {
                q.append_pair("sslmode", self.ssl_mode.as_str());
            }
            if let Some(cert) = &self.ssl_root_cert {
                q.append_pair("sslrootcert", &cert.to_string_lossy());
            }
            for (k, v) in &self.options {
                q.append_pair(k, v);
            }
        }
        let s = url.to_string();
        s.strip_suffix('?').map(str::to_owned).unwrap_or(s)
    }

    pub fn port_or_default(&self) -> Option<u16> {
        self.port.or(self.product().default_port())
    }

    pub fn option(&self, key: &str) -> Option<&str> {
        self.options.get(key).map(String::as_str)
    }

    /// Name to show in lists: the user-given name, or the target.
    pub fn display_name(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.clone();
        }
        // An unnamed SQLite file is known by its file name; the whole path
        // (often under a temp or app folder) says little and gets truncated.
        if self.kind == DriverKind::Sqlite
            && let Some(file) = self
                .database
                .as_deref()
                .and_then(|db| std::path::Path::new(db).file_name())
        {
            return file.to_string_lossy().into_owned();
        }
        self.display_target()
    }

    /// Stable key for "the same connection" across sessions: the saved id,
    /// or for an unsaved one (a URL) its scheme and target. Never includes
    /// the password.
    pub fn identity(&self) -> String {
        if !self.id.is_empty() {
            return self.id.clone();
        }
        format!("{}://{}", self.kind.url_scheme(), self.display_target())
    }

    /// Short label such as `postgres@localhost:5432/app`.
    pub fn display_target(&self) -> String {
        if self.kind == DriverKind::Sqlite {
            return self.database.clone().unwrap_or_default();
        }
        let mut s = String::new();
        if let Some(user) = &self.user {
            s.push_str(user);
            s.push('@');
        }
        s.push_str(&self.host);
        if let Some(port) = self.port_or_default() {
            s.push_str(&format!(":{port}"));
        }
        if let Some(db) = &self.database {
            s.push('/');
            s.push_str(db);
        }
        s
    }

    /// Server-side limits for every session of this connection, read from
    /// `options` (`statement_timeout`, `lock_timeout`,
    /// `idle_in_transaction_timeout`, in seconds; `0` turns one off).
    ///
    /// Production connections get a lock timeout and an idle-in-transaction
    /// timeout by default, so a statement from the editor cannot queue
    /// behind a lock (and pile the application's queries up behind it), and
    /// a forgotten open transaction cannot hold locks for hours. There is no
    /// default statement timeout: it would also cut long exports.
    pub fn session_timeouts(&self) -> SessionTimeouts {
        let production = self.environment == Environment::Production;
        let read = |key: &str, default: Option<u32>| match self.option(key) {
            Some(v) => v.trim().parse::<u32>().ok().filter(|&n| n > 0),
            None => default,
        };
        SessionTimeouts {
            statement_secs: read(OPT_STATEMENT_TIMEOUT, None),
            lock_secs: read(OPT_LOCK_TIMEOUT, production.then_some(10)),
            idle_in_transaction_secs: read(
                OPT_IDLE_IN_TRANSACTION_TIMEOUT,
                production.then_some(15 * 60),
            ),
        }
    }

    /// Check the fields a driver needs before trying to connect.
    pub fn validate(&self) -> Result<()> {
        if self.kind.is_networked() && self.host.trim().is_empty() {
            return Err(Error::Config("host is required".into()));
        }
        if self.kind == DriverKind::Sqlite
            && self.database.as_deref().unwrap_or("").trim().is_empty()
        {
            return Err(Error::Config("database file is required".into()));
        }
        if let Some(cert) = &self.ssl_root_cert
            && self.ssl_mode.verifies_certificate()
            && !cert.exists()
        {
            return Err(Error::Config(format!(
                "CA file not found: {}",
                cert.display()
            )));
        }
        if let Some(ssh) = &self.ssh {
            if !self.kind.is_networked() {
                return Err(Error::Config(format!(
                    "{} does not use the network, so it cannot use an SSH tunnel",
                    self.kind
                )));
            }
            ssh.validate()?;
        }
        Ok(())
    }
}

// Hand-written so the password never ends up in logs.
impl fmt::Debug for ConnectionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionConfig")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("product", &self.product)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .field("database", &self.database)
            .field("ssl_mode", &self.ssl_mode)
            .field("environment", &self.environment)
            .field("read_only", &self.read_only)
            .field("options", &self.options)
            .field("ssh", &self.ssh)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn unnamed_sqlite_shows_the_file_name() {
        let mut c = ConnectionConfig::new(DriverKind::Sqlite);
        c.database = Some("/tmp/some/dir/test.db".into());
        assert_eq!(c.display_name(), "test.db");
        assert_eq!(c.display_target(), "/tmp/some/dir/test.db");
        c.name = "Shop".into();
        assert_eq!(c.display_name(), "Shop");
    }

    #[test]
    fn identity_is_the_id_or_the_target_without_password() {
        let mut c = ConnectionConfig::new(DriverKind::Postgres);
        c.host = "db.local".into();
        c.user = Some("app".into());
        c.password = Some("secret".into());
        c.database = Some("shop".into());
        assert_eq!(c.identity(), "postgres://app@db.local:5432/shop");
        assert!(!c.identity().contains("secret"));
        c.id = "abc".into();
        assert_eq!(c.identity(), "abc");
    }

    use super::*;

    #[test]
    fn session_timeouts_default_on_production_only() {
        let mut c = ConnectionConfig::new(DriverKind::Postgres);
        assert_eq!(c.session_timeouts(), SessionTimeouts::default());
        c.environment = Environment::Production;
        let t = c.session_timeouts();
        assert_eq!(t.lock_secs, Some(10));
        assert_eq!(t.idle_in_transaction_secs, Some(900));
        assert_eq!(t.statement_secs, None);
        c.options.insert(OPT_LOCK_TIMEOUT.into(), "0".into());
        c.options.insert(OPT_STATEMENT_TIMEOUT.into(), "60".into());
        let t = c.session_timeouts();
        assert_eq!(t.lock_secs, None, "0 turns the default off");
        assert_eq!(t.statement_secs, Some(60));
    }

    #[test]
    fn parses_postgres_url() {
        let c = ConnectionConfig::from_url(
            "postgresql://alice:p%40ss@db.local:6543/sales?sslmode=verify-full&application_name=x",
        )
        .unwrap();
        assert_eq!(c.kind, DriverKind::Postgres);
        assert_eq!(c.host, "db.local");
        assert_eq!(c.port, Some(6543));
        assert_eq!(c.user.as_deref(), Some("alice"));
        assert_eq!(c.password.as_deref(), Some("p@ss"));
        assert_eq!(c.database.as_deref(), Some("sales"));
        assert_eq!(c.ssl_mode, SslMode::VerifyFull);
        assert_eq!(c.option("application_name"), Some("x"));
        assert_eq!(c.option("sslmode"), None);
        assert_eq!(c.display_target(), "alice@db.local:6543/sales");
    }

    #[test]
    fn parses_mysql_ssl_spelling() {
        let c = ConnectionConfig::from_url("mysql://root@h/app?ssl-mode=VERIFY_IDENTITY").unwrap();
        assert_eq!(c.kind, DriverKind::MySql);
        assert_eq!(c.ssl_mode, SslMode::VerifyFull);
    }

    #[test]
    fn product_schemes_pick_the_product_its_port_and_its_tls_policy() {
        let c = ConnectionConfig::from_url("cockroachdb://root@h/defaultdb").unwrap();
        assert_eq!(c.kind, DriverKind::Postgres);
        assert_eq!(c.product(), Product::CockroachDb);
        assert_eq!(c.port_or_default(), Some(26257));

        let c = ConnectionConfig::from_url("neon://u:p@ep-x.neon.tech/neondb").unwrap();
        assert_eq!(c.product(), Product::Neon);
        assert_eq!(
            c.ssl_mode,
            SslMode::Require,
            "hosted services start at require"
        );
        // The URL says nothing about TLS, so it is not written back either.
        assert_eq!(c.to_url(), "neon://u@ep-x.neon.tech/neondb");

        let c = ConnectionConfig::from_url("tidb://root@h/test?sslmode=disable").unwrap();
        assert_eq!(c.kind, DriverKind::MySql);
        assert_eq!(c.ssl_mode, SslMode::Disable, "an explicit sslmode wins");
        assert_eq!(c.port_or_default(), Some(4000));
        assert_eq!(c.to_url(), "tidb://root@h/test?sslmode=disable");
    }

    #[test]
    fn a_connection_saved_before_products_is_the_plain_driver() {
        let c = ConnectionConfig::new(DriverKind::MySql);
        assert_eq!(c.product, None);
        assert_eq!(c.product(), Product::MySql);
        // A product of another driver is ignored rather than trusted.
        let mut c = ConnectionConfig::new(DriverKind::MySql);
        c.product = Some(Product::CockroachDb);
        assert_eq!(c.product(), Product::MySql);
    }

    #[test]
    fn default_port_and_no_database() {
        let c = ConnectionConfig::from_url("postgres://localhost").unwrap();
        assert_eq!(c.port, None);
        assert_eq!(c.port_or_default(), Some(5432));
        assert_eq!(c.database, None);
        assert_eq!(c.user, None);
        assert_eq!(c.ssl_mode, SslMode::Prefer);
    }

    #[test]
    fn parses_sqlite_path() {
        let c = ConnectionConfig::from_url("sqlite:///tmp/app.db").unwrap();
        assert_eq!(c.kind, DriverKind::Sqlite);
        assert_eq!(c.database.as_deref(), Some("/tmp/app.db"));
        assert_eq!(c.to_url(), "sqlite:///tmp/app.db");
    }

    #[test]
    fn url_round_trip_omits_password() {
        let url = "postgres://bob:secret@db:5433/app?sslmode=require&connect_timeout=5";
        let c = ConnectionConfig::from_url(url).unwrap();
        let back = c.to_url();
        assert!(!back.contains("secret"), "{back}");
        let again = ConnectionConfig::from_url(&back).unwrap();
        assert_eq!(again.host, "db");
        assert_eq!(again.port, Some(5433));
        assert_eq!(again.ssl_mode, SslMode::Require);
        assert_eq!(again.option("connect_timeout"), Some("5"));
    }

    #[test]
    fn rejects_unknown_scheme_and_sslmode() {
        assert!(matches!(
            ConnectionConfig::from_url("oracle://x"),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            ConnectionConfig::from_url("postgres://h?sslmode=maybe"),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn validate_requires_host_or_file() {
        let mut c = ConnectionConfig::new(DriverKind::Postgres);
        c.host.clear();
        assert!(c.validate().is_err());
        let c = ConnectionConfig::new(DriverKind::Sqlite);
        assert!(c.validate().is_err());
    }

    #[test]
    fn debug_hides_password() {
        let c = ConnectionConfig::from_url("postgres://u:secret@h/db").unwrap();
        assert!(!format!("{c:?}").contains("secret"));
    }

    #[test]
    fn ssh_settings_round_trip_without_secret() {
        let mut c = ConnectionConfig::from_url("postgres://u@db.internal/app").unwrap();
        c.ssh = Some(SshConfig {
            host: "bastion".into(),
            user: "deploy".into(),
            auth: SshAuth::Password,
            secret: Some("hunter2".into()),
            ..SshConfig::default()
        });
        c.validate().unwrap();
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("hunter2"), "{json}");
        assert!(!format!("{c:?}").contains("hunter2"));
        let back: ConnectionConfig = serde_json::from_str(&json).unwrap();
        let ssh = back.ssh.unwrap();
        assert_eq!((ssh.host.as_str(), ssh.port), ("bastion", 22));
        assert_eq!(ssh.display_target(), "deploy@bastion");

        c.ssh.as_mut().unwrap().user.clear();
        assert!(c.validate().is_err());
        let mut lite = ConnectionConfig::new(DriverKind::Sqlite);
        lite.database = Some("x.db".into());
        lite.ssh = Some(SshConfig::default());
        assert!(lite.validate().is_err());
    }

    fn bastion() -> SshConfig {
        SshConfig {
            host: "bastion".into(),
            user: "deploy".into(),
            auth: SshAuth::Password,
            secret: Some("pw".into()),
            ..SshConfig::default()
        }
    }

    #[test]
    fn jump_hosts_parse_in_order_and_inherit_the_sign_in() {
        let ssh = bastion();
        let jumps = ssh
            .parse_jumps("alice@edge.example.com:2222, gate", &[])
            .unwrap();
        assert_eq!(jumps.len(), 2);
        assert_eq!(
            (
                jumps[0].user.as_str(),
                jumps[0].host.as_str(),
                jumps[0].port
            ),
            ("alice", "edge.example.com", 2222)
        );
        // No user: the bastion's; no port: 22; the same way of signing in.
        assert_eq!(
            (
                jumps[1].user.as_str(),
                jumps[1].host.as_str(),
                jumps[1].port
            ),
            ("deploy", "gate", 22)
        );
        assert_eq!(jumps[1].auth, SshAuth::Password);
        let ssh = SshConfig { jumps, ..ssh };
        assert_eq!(
            ssh.display_chain(),
            "alice@edge.example.com:2222 → deploy@gate → deploy@bastion"
        );
        assert_eq!(ssh.jumps_text(), "alice@edge.example.com:2222, deploy@gate");
    }

    #[test]
    fn jump_host_text_accepts_ipv6_and_rejects_nonsense() {
        let ssh = bastion();
        let hop = &ssh.parse_jumps("u@[::1]:2200", &[]).unwrap()[0];
        assert_eq!((hop.host.as_str(), hop.port), ("::1", 2200));
        let hop = &ssh.parse_jumps("[fe80::1]", &[]).unwrap()[0];
        assert_eq!((hop.host.as_str(), hop.port), ("fe80::1", 22));
        for bad in ["@host", "host:abc", "a@b@", "::1", "host:", "[::1"] {
            assert!(ssh.parse_jumps(bad, &[]).is_err(), "`{bad}` should fail");
        }
        assert!(ssh.parse_jumps("  ,  ", &[]).unwrap().is_empty());
    }

    #[test]
    fn known_jump_hosts_keep_their_own_settings() {
        let ssh = bastion();
        let custom = SshConfig {
            host: "gate".into(),
            user: "deploy".into(),
            auth: SshAuth::Agent,
            ..SshConfig::default()
        };
        let jumps = ssh
            .parse_jumps("gate, other", std::slice::from_ref(&custom))
            .unwrap();
        assert_eq!(jumps[0], custom, "an existing hop is kept as it is");
        assert_eq!(
            jumps[1].auth,
            SshAuth::Password,
            "a new one follows the bastion"
        );
    }

    #[test]
    fn route_ends_with_the_bastion_and_shares_the_secret_where_it_fits() {
        let mut ssh = bastion();
        ssh.jumps = vec![
            SshConfig {
                host: "a".into(),
                user: "u".into(),
                auth: SshAuth::Password,
                ..SshConfig::default()
            },
            SshConfig {
                host: "b".into(),
                user: "u".into(),
                auth: SshAuth::Agent,
                ..SshConfig::default()
            },
        ];
        let route = ssh.route();
        let hosts: Vec<_> = route.iter().map(|h| h.host.as_str()).collect();
        assert_eq!(hosts, ["a", "b", "bastion"]);
        assert_eq!(
            route[0].secret.as_deref(),
            Some("pw"),
            "same sign-in: same secret"
        );
        assert_eq!(route[1].secret, None, "an agent needs none");
        assert!(route.iter().all(|h| h.jumps.is_empty()));

        // A key passphrase belongs to its key: another key file gets none.
        let key = |path: &str| SshConfig {
            host: "h".into(),
            user: "u".into(),
            auth: SshAuth::Key,
            key_path: Some(path.into()),
            ..SshConfig::default()
        };
        let mut ssh = key("/k/main");
        ssh.secret = Some("phrase".into());
        ssh.jumps = vec![key("/k/main"), key("/k/other")];
        let route = ssh.route();
        assert_eq!(route[0].secret.as_deref(), Some("phrase"), "same key file");
        assert_eq!(route[1].secret, None, "a different key file");
    }

    #[test]
    fn jump_hosts_are_validated_and_saved_without_secrets() {
        let mut c = ConnectionConfig::from_url("postgres://u@db.internal/app").unwrap();
        let mut ssh = bastion();
        ssh.jumps = ssh.parse_jumps("gate", &[]).unwrap();
        c.ssh = Some(ssh);
        c.validate().unwrap();
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains("gate") && !json.contains("pw"), "{json}");
        let back: ConnectionConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.ssh.unwrap().jumps.len(), 1);

        c.ssh.as_mut().unwrap().jumps[0].user.clear();
        let err = c.validate().unwrap_err().to_string();
        assert!(err.contains("jump host"), "{err}");

        // Connections saved before jump hosts existed still load.
        let old = r#"{"host":"bastion","user":"x"}"#;
        let ssh: SshConfig = serde_json::from_str(old).unwrap();
        assert!(ssh.jumps.is_empty());
        let json = serde_json::to_string(&ssh).unwrap();
        assert!(
            !json.contains("jumps"),
            "an empty list is not written: {json}"
        );
    }

    #[test]
    fn password_is_not_serialized() {
        let c = ConnectionConfig::from_url("postgres://u:secret@h/db").unwrap();
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("secret"), "{json}");
    }
}
