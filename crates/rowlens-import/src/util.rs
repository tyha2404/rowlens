//! Pieces the readers of several tools share: turning what a file said into a
//! [`Candidate`], telling the kind of database from a driver name, and the
//! small encodings some tools wrap their files in.

use rowlens_core::{ConnectionConfig, Product, SshAuth, SshConfig, SslMode};
use serde_json::Value;

use crate::Candidate;

/// What a tool saved about one connection, before it becomes a [`Candidate`].
#[derive(Debug, Default)]
pub(crate) struct Fields {
    pub name: String,
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub database: Option<String>,
    /// The database file (SQLite).
    pub file: Option<String>,
    pub ssh: Option<SshConfig>,
    /// `Some(true)`: TLS required; `Some(false)`: turned off; `None`: the default.
    pub tls: Option<bool>,
    pub read_only: bool,
}

/// Check what is needed for `product` and make the candidate. `no_password`
/// is said when a networked connection comes without its password (why the
/// other tool did not give it).
pub(crate) fn candidate(
    product: Product,
    f: Fields,
    no_password: &str,
) -> Result<Candidate, String> {
    let mut config = ConnectionConfig::for_product(product);
    let mut notes = Vec::new();
    let some = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    if product == Product::Sqlite {
        config.database = Some(some(f.file.or(f.database)).ok_or("it has no database file")?);
    } else {
        let host = f.host.trim();
        if host.is_empty() {
            return Err("it has no host".into());
        }
        config.host = host.to_owned();
        config.port = f.port.filter(|p| *p != 0);
        config.user = some(f.user);
        config.database = some(f.database);
        config.password = f.password.filter(|p| !p.is_empty());
        config.remember_password = config.password.is_some();
        if config.password.is_none() && config.kind.is_networked() {
            notes.push(no_password.to_owned());
        }
        match f.tls {
            // Required by the other tool: at least Require (a stricter default stays).
            Some(true) if matches!(config.ssl_mode, SslMode::Disable | SslMode::Prefer) => {
                config.ssl_mode = SslMode::Require
            }
            Some(false) => config.ssl_mode = SslMode::Disable,
            _ => {}
        }
        config.ssh = f.ssh.filter(|s| !s.host.trim().is_empty());
    }
    config.read_only = f.read_only;
    let name = f.name.trim();
    config.name = if name.is_empty() {
        config.host.clone()
    } else {
        name.to_owned()
    };
    crate::jdbc::refine_product(&mut config, "");
    Ok(Candidate { config, notes })
}

/// An SSH tunnel: by key when a key file is given, else by password when one
/// is, else through the agent.
pub(crate) fn tunnel(
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    key: Option<String>,
    password: Option<String>,
) -> Option<SshConfig> {
    let host = host
        .map(|h| h.trim().to_owned())
        .filter(|h| !h.is_empty())?;
    // `host:port` in one field (MySQL Workbench).
    let (host, port) = match (host.rsplit_once(':'), port) {
        (Some((h, p)), None) if p.parse::<u16>().is_ok() => (h.to_owned(), p.parse().ok()),
        _ => (host, port),
    };
    let key = key.filter(|k| !k.trim().is_empty());
    let password = password.filter(|p| !p.is_empty());
    let auth = match (&key, &password) {
        (Some(_), _) => SshAuth::Key,
        (None, Some(_)) => SshAuth::Password,
        (None, None) => SshAuth::Agent,
    };
    Some(SshConfig {
        host,
        port: port.filter(|p| *p != 0).unwrap_or(22),
        user: user.unwrap_or_default(),
        auth,
        key_path: key.map(Into::into),
        secret: if auth == SshAuth::Password {
            password
        } else {
            None
        },
        ..SshConfig::default()
    })
}

/// The Rowlens product for another tool's name of a database ("PostgreSQL
/// Server", `postgres@dbgate-plugin-postgres`, `MSSQL`…). `None`: one
/// Rowlens cannot connect to.
pub(crate) fn product_named(name: &str) -> Option<Product> {
    let n = name.to_ascii_lowercase();
    let has = |s: &str| n.contains(s);
    Some(
        if has("redshift") || has("libsql") || has("duckdb") || has("clickhouse") {
            return None;
        } else if has("cockroach") {
            Product::CockroachDb
        } else if has("yugabyte") {
            Product::YugabyteDb
        } else if has("timescale") {
            Product::TimescaleDb
        } else if has("postgres") || has("pgsql") || n == "pg" {
            Product::Postgres
        } else if has("tidb") {
            Product::TiDb
        } else if has("mysql") || has("maria") {
            Product::MySql
        } else if has("mssql") || has("sqlserver") || has("sql server") || has("microsoft") {
            Product::SqlServer
        } else if has("sqlite") {
            Product::Sqlite
        } else if has("mongo") {
            Product::MongoDb
        } else if has("redis") {
            Product::Redis
        } else {
            return None;
        },
    )
}

/// A JSON string, or a number written as one; empty strings are `None`.
pub(crate) fn text(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn port(value: &Value, key: &str) -> Option<u16> {
    text(value, key).and_then(|p| p.trim().parse().ok())
}

/// `true`, `1` and `"true"` alike.
pub(crate) fn flag(value: &Value, key: &str) -> bool {
    match value.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().is_some_and(|n| n != 0),
        Some(Value::String(s)) => s == "1" || s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

pub(crate) fn hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Undo the npm `simple-encryptor` package (Beekeeper Studio, DbGate):
/// `hmac(64 hex) iv(32 hex) base64(AES-256-CBC(JSON))`, keyed by
/// SHA-256 of `key`. The JSON is a string for a password.
pub(crate) fn simple_decrypt(key: &str, stored: &str) -> Option<String> {
    use aes::Aes256;
    use base64::Engine as _;
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockDecryptMut, KeyIvInit};
    use sha2::Digest as _;

    let stored = stored.trim();
    let iv = hex(stored.get(64..96)?)?;
    let mut data = base64::engine::general_purpose::STANDARD
        .decode(stored.get(96..)?)
        .ok()?;
    let key = sha2::Sha256::digest(key.as_bytes());
    let plain = cbc::Decryptor::<Aes256>::new_from_slices(&key, &iv)
        .ok()?
        .decrypt_padded_mut::<Pkcs7>(&mut data)
        .ok()?;
    let json = std::str::from_utf8(plain).ok()?;
    Some(match serde_json::from_str::<Value>(json).ok()? {
        Value::String(s) => s,
        other => other.to_string(),
    })
}

/// VS Code style settings: JSON with `//` and `/* */` comments and trailing
/// commas. Returns plain JSON.
pub(crate) fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (',', _) => {
                // A comma whose next significant character closes the list.
                let rest: String = chars.clone().collect();
                let next = strip_jsonc_lookahead(&rest);
                if !matches!(next, Some('}' | ']')) {
                    out.push(',');
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// The next character that is not blank or inside a comment.
fn strip_jsonc_lookahead(rest: &str) -> Option<char> {
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            (c, _) if c.is_whitespace() => {}
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (c, _) => return Some(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_names_of_other_tools() {
        for (name, want) in [
            ("PostgreSQL Server", Some(Product::Postgres)),
            ("postgres@dbgate-plugin-postgres", Some(Product::Postgres)),
            (
                "cockroach@dbgate-plugin-postgres",
                Some(Product::CockroachDb),
            ),
            ("MSSQL Server", Some(Product::SqlServer)),
            ("mariadb", Some(Product::MySql)),
            ("TiDB", Some(Product::TiDb)),
            ("SQLite", Some(Product::Sqlite)),
            ("mongo@dbgate-plugin-mongo", Some(Product::MongoDb)),
            ("AWS Redshift", None),
            ("oracle", None),
        ] {
            assert_eq!(product_named(name), want, "{name}");
        }
    }

    #[test]
    fn jsonc_loses_comments_and_trailing_commas_but_not_strings() {
        let text = r#"{
            // a comment
            "a": "http://x // not a comment", /* block */
            "b": [1, 2,],
            "c": {"d": "e",},
        }"#;
        let v: Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(v["a"], "http://x // not a comment");
        assert_eq!(v["b"], serde_json::json!([1, 2]));
        assert_eq!(v["c"]["d"], "e");
    }

    #[test]
    fn simple_encryptor_round_trip() {
        use aes::Aes256;
        use base64::Engine as _;
        use cbc::cipher::block_padding::Pkcs7;
        use cbc::cipher::{BlockEncryptMut, KeyIvInit};
        use sha2::Digest as _;
        let key = sha2::Sha256::digest(b"k3y");
        let iv = [7u8; 16];
        let plain = br#""s3cret""#;
        let mut buf = plain.to_vec();
        buf.resize(32, 0);
        let ct = cbc::Encryptor::<Aes256>::new_from_slices(&key, &iv)
            .unwrap()
            .encrypt_padded_mut::<Pkcs7>(&mut buf, plain.len())
            .unwrap()
            .to_vec();
        let iv_hex: String = iv.iter().map(|b| format!("{b:02x}")).collect();
        let stored = format!(
            "{}{iv_hex}{}",
            "0".repeat(64),
            base64::engine::general_purpose::STANDARD.encode(ct)
        );
        assert_eq!(simple_decrypt("k3y", &stored).as_deref(), Some("s3cret"));
        assert_eq!(simple_decrypt("wrong", &stored), None);
    }

    #[test]
    fn tunnels_pick_their_way_in() {
        let t = tunnel(Some("gw:2222".into()), None, Some("me".into()), None, None).unwrap();
        assert_eq!(
            (t.host.as_str(), t.port, t.auth),
            ("gw", 2222, SshAuth::Agent)
        );
        let t = tunnel(
            Some("gw".into()),
            None,
            None,
            Some("/k".into()),
            Some("p".into()),
        )
        .unwrap();
        assert_eq!((t.port, t.auth, t.secret), (22, SshAuth::Key, None));
        assert!(tunnel(Some(" ".into()), None, None, None, None).is_none());
    }
}
