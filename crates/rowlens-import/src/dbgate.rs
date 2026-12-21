//! DbGate: `connections.jsonl` in `~/.dbgate`, one JSON object per line.
//! Secret fields start with `crypt:` and are encrypted with the npm
//! `simple-encryptor`, keyed by the `encryptionKey` in `.key` next to it.

use std::path::Path;

use rowlens_core::ConnectionConfig;
use serde_json::Value;

use crate::util::{Fields, candidate, flag, port, product_named, simple_decrypt, text, tunnel};
use crate::{Candidate, Import, Skipped, Source};

/// The key DbGate encrypts its `.key` file with (`crypting.js`).
const OUTER_KEY: &str = "mQAUaXhavRGJDxDTXSCg7Ej0xMmGCrx6OKA07DIMBiDcYYkvkaXjTAzPUEHEHEf9";

pub fn read(path: &Path) -> Result<Import, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let key = path
        .parent()
        .and_then(|dir| crate::beekeeper::file_key(dir, OUTER_KEY));
    Ok(parse(&text, key.as_deref()))
}

pub(crate) fn parse(lines: &str, key: Option<&str>) -> Import {
    let mut import = Import::new(Source::DbGate);
    let secret = |entry: &Value, field: &str| -> Option<String> {
        let stored = text(entry, field)?;
        match stored.strip_prefix("crypt:") {
            Some(enc) => simple_decrypt(key?, enc),
            None => Some(stored),
        }
    };
    for line in lines.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let name = text(&entry, "displayName")
            .or_else(|| text(&entry, "server"))
            .unwrap_or_default();
        match connection(&entry, &name, &secret) {
            Ok(c) => import.candidates.push(c),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
    import
}

fn connection(
    entry: &Value,
    name: &str,
    secret: &dyn Fn(&Value, &str) -> Option<String>,
) -> Result<Candidate, String> {
    let engine = text(entry, "engine").unwrap_or_default();
    let kind = engine.split('@').next().unwrap_or_default();
    let product = product_named(kind).ok_or_else(|| format!("{kind} is not supported yet"))?;
    let why = "DbGate did not save its password (or its key file could not be read): \
               enter it the first time you connect.";
    if flag(entry, "useDatabaseUrl") {
        let url = text(entry, "databaseUrl").ok_or("it has no database URL")?;
        let mut config = ConnectionConfig::from_url(&url).map_err(|e| e.to_string())?;
        config.name = name.to_owned();
        config.remember_password = config.password.is_some();
        return Ok(Candidate {
            config,
            notes: Vec::new(),
        });
    }
    if text(entry, "socketPath").is_some() && text(entry, "server").is_none() {
        return Err("it connects through a socket, not a host".into());
    }
    let ssh = flag(entry, "useSshTunnel")
        .then(|| {
            let keyfile = (text(entry, "sshMode").as_deref() == Some("keyFile"))
                .then(|| text(entry, "sshKeyfile"))
                .flatten();
            tunnel(
                text(entry, "sshHost"),
                port(entry, "sshPort"),
                text(entry, "sshLogin"),
                keyfile,
                secret(entry, "sshPassword"),
            )
        })
        .flatten();
    let fields = Fields {
        name: name.to_owned(),
        host: text(entry, "server").unwrap_or_default(),
        port: port(entry, "port"),
        user: text(entry, "user"),
        password: secret(entry, "password"),
        database: text(entry, "defaultDatabase"),
        file: text(entry, "databaseFile"),
        ssh,
        tls: flag(entry, "useSsl").then_some(true),
        read_only: flag(entry, "isReadOnly"),
    };
    candidate(product, fields, why)
}

#[cfg(test)]
mod tests {
    use rowlens_core::Product;

    use super::*;
    use crate::beekeeper::tests::encrypt;

    #[test]
    fn reads_lines_and_decrypts_passwords() {
        let dir = tempfile::tempdir().unwrap();
        let inner = "k1";
        std::fs::write(
            dir.path().join(".key"),
            encrypt(OUTER_KEY, &serde_json::json!({"encryptionKey": inner})),
        )
        .unwrap();
        let pw = format!("crypt:{}", encrypt(inner, &Value::String("s3cret".into())));
        let lines = [
            serde_json::json!({"_id": "1", "displayName": "Shop", "engine": "postgres@dbgate-plugin-postgres",
                "server": "pg.example.com", "port": "5433", "user": "ana", "password": pw,
                "defaultDatabase": "shop", "isReadOnly": true}),
            serde_json::json!({"_id": "2", "engine": "sqlite@dbgate-plugin-sqlite", "databaseFile": "/tmp/a.db", "displayName": "Lite"}),
            serde_json::json!({"_id": "3", "engine": "mysql@dbgate-plugin-mysql", "server": "my", "user": "root", "password": "plain"}),
            serde_json::json!({"_id": "4", "engine": "oracle@dbgate-plugin-oracle", "server": "o", "displayName": "Ora"}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        let path = dir.path().join("connections.jsonl");
        std::fs::write(&path, lines).unwrap();

        let import = read(&path).unwrap();
        assert_eq!(import.source, Source::DbGate);
        let c: Vec<_> = import.candidates.iter().map(|c| &c.config).collect();
        assert_eq!(c.len(), 3);
        assert_eq!(
            (c[0].port, c[0].password.as_deref(), c[0].read_only),
            (Some(5433), Some("s3cret"), true)
        );
        assert_eq!(
            (c[1].product(), c[1].database.as_deref()),
            (Product::Sqlite, Some("/tmp/a.db"))
        );
        assert_eq!(
            (c[2].name.as_str(), c[2].password.as_deref()),
            ("my", Some("plain"))
        );
        assert_eq!(import.skipped[0].name, "Ora");

        // Without the key file the password is left out, and said so.
        std::fs::remove_file(dir.path().join(".key")).unwrap();
        let import = read(&path).unwrap();
        assert!(import.candidates[0].config.password.is_none());
        assert!(import.candidates[0].notes[0].contains("password"));
    }
}
