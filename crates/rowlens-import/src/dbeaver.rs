//! DBeaver: `.dbeaver/data-sources.json` (connections) and the sibling
//! `credentials-config.json` (user names and passwords).
//!
//! DBeaver encrypts the credentials file with AES-128-CBC under a key that is
//! the same in every installation (it is in DBeaver's open source code): the
//! encryption only keeps the file from being read at a glance. Importing
//! reads it the way DBeaver itself does, on the machine that holds the file.

use aes::Aes128;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use rowlens_core::{ConnectionConfig, Environment, Product, SshAuth, SshConfig};
use serde_json::Value;

use crate::jdbc::{from_jdbc, refine_product};
use crate::{Candidate, Import, Skipped, Source};

const KEY: [u8; 16] = [
    0xBA, 0xBB, 0x4A, 0x9F, 0x77, 0x4A, 0xB8, 0x53, 0xC9, 0x6C, 0x2D, 0x65, 0x3D, 0xFE, 0x54, 0x4A,
];

/// The JSON inside `credentials-config.json` (`iv (16 bytes) + ciphertext`).
pub fn decrypt_credentials(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 32 || !bytes.len().is_multiple_of(16) {
        return Err("credentials-config.json is not an encrypted DBeaver file".into());
    }
    let (iv, data) = bytes.split_at(16);
    let mut buf = data.to_vec();
    let plain = cbc::Decryptor::<Aes128>::new(&KEY.into(), iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|_| "could not decrypt credentials-config.json".to_string())?;
    String::from_utf8(plain.to_vec()).map_err(|_| "credentials-config.json is not text".into())
}

/// `credentials`: the decrypted text of `credentials-config.json`, when the
/// file was there.
pub fn parse(data_sources: &str, credentials: Option<&str>) -> Result<Import, String> {
    let root: Value = serde_json::from_str(data_sources)
        .map_err(|e| format!("data-sources.json is not valid JSON: {e}"))?;
    let creds: Option<Value> = credentials
        .map(|text| serde_json::from_str(text).map_err(|e| format!("credentials: {e}")))
        .transpose()?;
    let connections = root
        .get("connections")
        .and_then(Value::as_object)
        .ok_or("data-sources.json has no connections")?;

    let mut import = Import::new(Source::DBeaver);
    for (id, entry) in connections {
        let name = str_of(entry, "name").unwrap_or_default();
        match connection(id, entry, creds.as_ref(), credentials.is_some()) {
            Ok(candidate) => import.candidates.push(candidate),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
    Ok(import)
}

fn connection(
    id: &str,
    entry: &Value,
    creds: Option<&Value>,
    have_creds_file: bool,
) -> Result<Candidate, String> {
    let name = str_of(entry, "name").unwrap_or_default();
    let configuration = entry.get("configuration").unwrap_or(&Value::Null);
    let mut notes = Vec::new();

    // Prefer the JDBC URL: it carries the TLS settings and the exact form of
    // the address. Without one, build it from the plain fields.
    let mut config = match str_of(configuration, "url").filter(|u| u.starts_with("jdbc:")) {
        Some(url) => {
            let parsed = from_jdbc(&url)?;
            notes.extend(parsed.notes);
            parsed.config
        }
        None => from_fields(entry, configuration)?,
    };
    refine_product(
        &mut config,
        &format!(
            "{} {}",
            str_of(entry, "provider").unwrap_or_default(),
            str_of(entry, "driver").unwrap_or_default()
        ),
    );
    if config.kind.is_networked() {
        if let Some(host) = str_of(configuration, "host").filter(|h| !h.is_empty()) {
            config.host = host;
        }
        if let Some(port) = str_of(configuration, "port").and_then(|p| p.parse().ok()) {
            config.port = Some(port);
        }
    }
    if let Some(database) = str_of(configuration, "database").filter(|d| !d.is_empty()) {
        config.database = Some(database);
    }
    config.name = if name.is_empty() {
        config.host.clone()
    } else {
        name
    };
    config.group = str_of(entry, "folder").filter(|f| !f.is_empty());
    config.environment = match str_of(configuration, "type").as_deref() {
        Some("dev") => Environment::Development,
        Some("test") => Environment::Staging,
        Some("prod") => Environment::Production,
        _ => Environment::None,
    };
    config.read_only = configuration
        .get("read-only")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // Credentials: `{"<id>": {"#connection": {"user", "password"}, "network/ssh_tunnel": {…}}}`.
    let entry_creds = creds.and_then(|c| c.get(id));
    let main = entry_creds.and_then(|c| c.get("#connection"));
    if let Some(user) = main
        .and_then(|m| str_of(m, "user"))
        .filter(|u| !u.is_empty())
    {
        config.user = Some(user);
    }
    if let Some(password) = main
        .and_then(|m| str_of(m, "password"))
        .filter(|p| !p.is_empty())
    {
        config.password = Some(password);
    }
    if config.kind.is_networked() && config.password.is_none() {
        notes.push(
            match (
                have_creds_file,
                entry.get("save-password").and_then(Value::as_bool),
            ) {
                (_, Some(false)) => "DBeaver did not save a password for it.".to_owned(),
                (false, _) => "credentials-config.json was not found next to data-sources.json, \
                           so user and password are not imported."
                    .to_owned(),
                (true, _) => "No password was saved for it in DBeaver.".to_owned(),
            },
        );
    }
    config.remember_password = config.password.is_some();

    if let Some(handler) = configuration
        .get("handlers")
        .and_then(|h| h.get("ssh_tunnel"))
        .filter(|h| h.get("enabled").and_then(Value::as_bool).unwrap_or(false))
    {
        let ssh_creds = entry_creds.and_then(|c| c.get("network/ssh_tunnel"));
        config.ssh = Some(ssh_config(handler, ssh_creds));
        if handler
            .get("properties")
            .is_some_and(|p| p.get("jumpServer").is_some() || p.get("jumpServers").is_some())
        {
            notes.push("DBeaver's jump servers were not imported: add them as Jump hosts.".into());
        }
    }
    Ok(Candidate { config, notes })
}

fn ssh_config(handler: &Value, creds: Option<&Value>) -> SshConfig {
    let props = handler.get("properties").unwrap_or(&Value::Null);
    let auth = match str_of(props, "authType").as_deref() {
        Some("PASSWORD") => SshAuth::Password,
        Some("PUBLIC_KEY") => SshAuth::Key,
        _ => SshAuth::Agent,
    };
    let secret = creds
        .and_then(|c| str_of(c, "password"))
        .filter(|p| !p.is_empty() && auth != SshAuth::Agent);
    SshConfig {
        host: str_of(props, "host").unwrap_or_default(),
        port: str_of(props, "port")
            .and_then(|p| p.parse().ok())
            .unwrap_or(22),
        user: creds
            .and_then(|c| str_of(c, "user"))
            .or_else(|| str_of(props, "user"))
            .unwrap_or_default(),
        auth,
        key_path: str_of(props, "keyPath")
            .filter(|p| !p.is_empty() && auth == SshAuth::Key)
            .map(Into::into),
        secret,
        ..SshConfig::default()
    }
}

/// A connection saved without a JDBC URL: pick the product from the driver.
fn from_fields(entry: &Value, configuration: &Value) -> Result<ConnectionConfig, String> {
    let provider = str_of(entry, "provider").unwrap_or_default().to_lowercase();
    let driver = str_of(entry, "driver").unwrap_or_default().to_lowercase();
    let hint = format!("{provider} {driver}");
    let product = if hint.contains("postgres") {
        Product::Postgres
    } else if hint.contains("mysql") || hint.contains("mariadb") {
        Product::MySql
    } else if hint.contains("sqlserver") || hint.contains("mssql") {
        Product::SqlServer
    } else if hint.contains("sqlite") {
        Product::Sqlite
    } else if hint.contains("mongo") {
        Product::MongoDb
    } else if hint.contains("redis") {
        Product::Redis
    } else {
        return Err(format!(
            "the `{}` driver is not supported yet",
            provider.trim()
        ));
    };
    let mut config = ConnectionConfig::for_product(product);
    if product == Product::Sqlite {
        let path = str_of(configuration, "database")
            .or_else(|| str_of(configuration, "url"))
            .filter(|p| !p.is_empty())
            .ok_or("no database file")?;
        config.database = Some(path);
    }
    Ok(config)
}

/// A string field; DBeaver writes ports as strings and numbers alike.
fn str_of(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use aes::Aes128;
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockEncryptMut, KeyIvInit};
    use rowlens_core::{DriverKind, Environment, SshAuth};

    use super::*;

    const SOURCES: &str = r#"{
      "folders": {"Prod": {}},
      "connections": {
        "postgres-jdbc-1": {
          "provider": "postgresql", "driver": "postgres-jdbc",
          "name": "Shop", "save-password": true, "folder": "Prod",
          "configuration": {
            "host": "db.example.com", "port": "5433", "database": "shop",
            "url": "jdbc:postgresql://db.example.com:5433/shop",
            "type": "prod", "read-only": true,
            "handlers": {"ssh_tunnel": {"type": "tunnel", "enabled": true, "save-password": true,
              "properties": {"host": "bastion", "port": 22, "authType": "PUBLIC_KEY", "keyPath": "/k/id"}}}
          }
        },
        "mysql8-2": {
          "provider": "mysql", "driver": "mysql8", "name": "Local",
          "configuration": {"host": "localhost", "port": 3306, "type": "dev"}
        },
        "oracle-3": {"provider": "oracle", "driver": "oracle_thin", "name": "Old",
          "configuration": {"host": "x"}}
      }
    }"#;

    const CREDS: &str = r##"{
      "postgres-jdbc-1": {
        "#connection": {"user": "shop_rw", "password": "s3cret"},
        "network/ssh_tunnel": {"user": "deploy", "password": "pass-phrase"}
      }
    }"##;

    #[test]
    fn reads_connections_credentials_tunnels_and_environment() {
        let import = parse(SOURCES, Some(CREDS)).unwrap();
        assert_eq!(import.candidates.len(), 2);
        let shop = import
            .candidates
            .iter()
            .find(|c| c.config.name == "Shop")
            .unwrap();
        let c = &shop.config;
        assert_eq!(
            (c.kind, c.host.as_str(), c.port),
            (DriverKind::Postgres, "db.example.com", Some(5433))
        );
        assert_eq!(c.database.as_deref(), Some("shop"));
        assert_eq!(
            (c.user.as_deref(), c.password.as_deref()),
            (Some("shop_rw"), Some("s3cret"))
        );
        assert!(c.remember_password);
        assert_eq!(c.group.as_deref(), Some("Prod"));
        assert_eq!(c.environment, Environment::Production);
        assert!(c.read_only);
        let ssh = c.ssh.as_ref().unwrap();
        assert_eq!(
            (ssh.host.as_str(), ssh.user.as_str(), ssh.auth),
            ("bastion", "deploy", SshAuth::Key)
        );
        assert_eq!(ssh.secret.as_deref(), Some("pass-phrase"));
        assert!(shop.notes.is_empty(), "{:?}", shop.notes);
    }

    #[test]
    fn connections_without_a_url_use_the_fields_and_missing_passwords_are_explained() {
        let import = parse(SOURCES, Some(CREDS)).unwrap();
        let local = import
            .candidates
            .iter()
            .find(|c| c.config.name == "Local")
            .unwrap();
        assert_eq!(local.config.kind, DriverKind::MySql);
        assert_eq!(local.config.environment, Environment::Development);
        assert!(local.notes[0].contains("No password"), "{:?}", local.notes);
        let without = parse(SOURCES, None).unwrap();
        let local = without
            .candidates
            .iter()
            .find(|c| c.config.name == "Local")
            .unwrap();
        assert!(
            local.notes[0].contains("credentials-config.json"),
            "{:?}",
            local.notes
        );
        assert_eq!(import.skipped.len(), 1);
        assert_eq!(import.skipped[0].name, "Old");
    }

    #[test]
    fn credentials_file_decrypts_with_dbeavers_key() {
        let iv = [7u8; 16];
        let mut buf = CREDS.as_bytes().to_vec();
        let len = buf.len();
        buf.resize(len + 16, 0);
        let cipher = cbc::Encryptor::<Aes128>::new(&KEY.into(), &iv.into())
            .encrypt_padded_mut::<Pkcs7>(&mut buf, len)
            .unwrap()
            .to_vec();
        let mut file = iv.to_vec();
        file.extend(cipher);
        assert_eq!(decrypt_credentials(&file).unwrap(), CREDS);
        assert!(decrypt_credentials(b"too short").is_err());
        assert!(
            decrypt_credentials(&[0u8; 48]).is_err(),
            "garbage does not decrypt"
        );
    }

    #[test]
    fn not_a_data_sources_file_is_an_error() {
        assert!(parse("{}", None).is_err());
        assert!(parse("nope", None).is_err());
    }
}
