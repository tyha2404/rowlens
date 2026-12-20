//! TablePlus: `Connections.plist` in its data folder (a list of dictionaries).
//! Passwords are in the system keychain, so they are not imported.

use plist::{Dictionary, Value};
use rowlens_core::{ConnectionConfig, Environment, Product, SshAuth, SshConfig};

use crate::{Candidate, Import, Skipped, Source};

pub fn parse(bytes: &[u8]) -> Result<Import, String> {
    let value = Value::from_reader(std::io::Cursor::new(bytes))
        .map_err(|e| format!("Connections.plist is not a property list: {e}"))?;
    let items = value
        .as_array()
        .ok_or("Connections.plist is not a list of connections")?;

    let mut import = Import::new(Source::TablePlus);
    for item in items {
        let Some(d) = item.as_dictionary() else {
            continue;
        };
        let name = text(d, "ConnectionName").unwrap_or_default();
        match connection(d, &name) {
            Ok(candidate) => import.candidates.push(candidate),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
    Ok(import)
}

fn connection(d: &Dictionary, name: &str) -> Result<Candidate, String> {
    let driver = text(d, "Driver").unwrap_or_default();
    let product = match driver.to_ascii_lowercase().as_str() {
        "postgresql" | "postgres" => Product::Postgres,
        "cockroachdb" => Product::CockroachDb,
        "mysql" | "mariadb" => Product::MySql,
        "microsoftsqlserver" | "mssql" | "sqlserver" => Product::SqlServer,
        "sqlite" => Product::Sqlite,
        "mongo" | "mongodb" => Product::MongoDb,
        "redis" => Product::Redis,
        _ => return Err(format!("the {driver} driver is not supported yet")),
    };
    let mut config = ConnectionConfig::for_product(product);
    let mut notes = Vec::new();

    if product == Product::Sqlite {
        config.database = Some(
            text(d, "DatabasePath")
                .filter(|p| !p.is_empty())
                .ok_or("it has no database file")?,
        );
    } else {
        match text(d, "DatabaseHost").filter(|h| !h.is_empty()) {
            Some(host) => config.host = host,
            None if flag(d, "isUseSocket") => {
                return Err("it connects through a socket, not a host".into());
            }
            None => return Err("it has no host".into()),
        }
        config.port = text(d, "DatabasePort").and_then(|p| p.parse().ok());
        config.user = text(d, "DatabaseUser").filter(|u| !u.is_empty());
        config.database = text(d, "DatabaseName").filter(|n| !n.is_empty());
        notes.push(
            "TablePlus keeps passwords in the system keychain, so the password is not \
             imported: enter it the first time you connect."
                .into(),
        );
    }
    config.name = if name.is_empty() {
        config.host.clone()
    } else {
        name.to_owned()
    };
    // (TablePlus spells the key `Enviroment`.)
    let env = text(d, "Enviroment")
        .or_else(|| text(d, "Environment"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    config.environment = if env.contains("prod") {
        Environment::Production
    } else if env.contains("stag") {
        Environment::Staging
    } else if env.contains("dev") || env.contains("local") || env.contains("test") {
        Environment::Development
    } else {
        Environment::None
    };

    if flag(d, "isOverSSH") {
        let key = flag(d, "isUsePrivateKey");
        config.ssh = Some(SshConfig {
            host: text(d, "ServerAddress").unwrap_or_default(),
            port: text(d, "ServerPort")
                .and_then(|p| p.parse().ok())
                .unwrap_or(22),
            user: text(d, "ServerUser").unwrap_or_default(),
            auth: if key { SshAuth::Key } else { SshAuth::Password },
            key_path: text(d, "ServerPrivateKeyName")
                .filter(|p| key && !p.is_empty())
                .map(Into::into),
            ..SshConfig::default()
        });
    }
    config.remember_password = false;
    Ok(Candidate { config, notes })
}

/// Strings and numbers alike (TablePlus writes ports as strings).
fn text(d: &Dictionary, key: &str) -> Option<String> {
    match d.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Integer(i) => i.as_signed().map(|n| n.to_string()),
        _ => None,
    }
}

/// Booleans, or the 0/1 integers TablePlus often uses.
fn flag(d: &Dictionary, key: &str) -> bool {
    match d.get(key) {
        Some(Value::Boolean(b)) => *b,
        Some(Value::Integer(i)) => i.as_signed().is_some_and(|n| n != 0),
        Some(Value::String(s)) => s == "1" || s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use rowlens_core::{DriverKind, Environment, SshAuth};

    use super::*;

    fn plist_of(items: Vec<Dictionary>) -> Vec<u8> {
        let mut out = Vec::new();
        plist::to_writer_xml(
            &mut out,
            &Value::Array(items.into_iter().map(Value::Dictionary).collect()),
        )
        .unwrap();
        out
    }

    fn dict(pairs: &[(&str, Value)]) -> Dictionary {
        let mut d = Dictionary::new();
        for (k, v) in pairs {
            d.insert((*k).to_owned(), v.clone());
        }
        d
    }

    fn s(v: &str) -> Value {
        Value::String(v.into())
    }

    #[test]
    fn reads_drivers_hosts_environment_and_tunnels() {
        let bytes = plist_of(vec![
            dict(&[
                ("ConnectionName", s("Shop")),
                ("Driver", s("PostgreSQL")),
                ("DatabaseHost", s("db.example.com")),
                ("DatabasePort", s("5433")),
                ("DatabaseName", s("shop")),
                ("DatabaseUser", s("ana")),
                ("Enviroment", s("production")),
                ("isOverSSH", Value::Integer(1.into())),
                ("ServerAddress", s("bastion")),
                ("ServerPort", s("2222")),
                ("ServerUser", s("deploy")),
                ("isUsePrivateKey", Value::Integer(1.into())),
                ("ServerPrivateKeyName", s("/home/me/.ssh/id")),
            ]),
            dict(&[
                ("ConnectionName", s("Logs")),
                ("Driver", s("Mongo")),
                ("DatabaseHost", s("mongo.local")),
                ("DatabasePort", s("27017")),
                ("isOverSSH", Value::Integer(0.into())),
                ("Enviroment", s("local")),
            ]),
            dict(&[("ConnectionName", s("Old")), ("Driver", s("Oracle"))]),
            dict(&[
                ("ConnectionName", s("Local file")),
                ("Driver", s("SQLite")),
                ("DatabasePath", s("/tmp/app.db")),
            ]),
        ]);
        let import = parse(&bytes).unwrap();
        assert_eq!(import.candidates.len(), 3);
        assert_eq!(import.skipped.len(), 1);
        assert!(import.skipped[0].reason.contains("Oracle"));

        let pg = &import.candidates[0];
        let c = &pg.config;
        assert_eq!(
            (c.kind, c.name.as_str(), c.port),
            (DriverKind::Postgres, "Shop", Some(5433))
        );
        assert_eq!(
            (c.user.as_deref(), c.database.as_deref()),
            (Some("ana"), Some("shop"))
        );
        assert_eq!(c.environment, Environment::Production);
        let ssh = c.ssh.as_ref().unwrap();
        assert_eq!(
            (ssh.host.as_str(), ssh.port, ssh.auth),
            ("bastion", 2222, SshAuth::Key)
        );
        assert!(pg.notes[0].contains("keychain"));

        let mongo = &import.candidates[1].config;
        assert_eq!(mongo.kind, DriverKind::MongoDb);
        assert_eq!(mongo.environment, Environment::Development);
        assert!(mongo.ssh.is_none());

        let sqlite = &import.candidates[2].config;
        assert_eq!(sqlite.database.as_deref(), Some("/tmp/app.db"));
    }

    #[test]
    fn socket_and_hostless_entries_are_reported() {
        let bytes = plist_of(vec![
            dict(&[
                ("ConnectionName", s("Socket")),
                ("Driver", s("MySQL")),
                ("isUseSocket", Value::Integer(1.into())),
            ]),
            dict(&[("ConnectionName", s("Empty")), ("Driver", s("MySQL"))]),
        ]);
        let import = parse(&bytes).unwrap();
        assert!(import.candidates.is_empty());
        assert_eq!(import.skipped.len(), 2);
        assert!(parse(b"not a plist").is_err());
    }
}
