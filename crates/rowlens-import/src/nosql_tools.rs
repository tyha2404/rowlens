//! MongoDB and Redis tools:
//! - Robo 3T: `robo3t.json` in `~/.3T/robo-3t/<version>`. Passwords are
//!   encrypted with Qt's SimpleCrypt, keyed by the number in `robo3t.key`
//!   one folder up.
//! - RedisInsight: the `database_instance` table of `redisinsight.db`
//!   (SQLite). Passwords stored in clear are taken; encrypted ones use a key
//!   from the system keychain and are not.
//! - RESP.app (Redis Desktop Manager): `connections.json`, a list of
//!   connections and groups; passwords are in clear.

use std::path::Path;

use base64::Engine as _;
use rowlens_core::Product;
use serde_json::Value;

use crate::util::{Fields, candidate, flag, port, text, tunnel};
use crate::{Candidate, Import, Skipped, Source};

pub fn read_robo3t(path: &Path) -> Result<Import, String> {
    let json = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    // `…/robo-3t/1.4.4/robo3t.json` → `…/robo-3t/robo3t.key`.
    let key = path
        .parent()
        .and_then(Path::parent)
        .and_then(|dir| std::fs::read_to_string(dir.join("robo3t.key")).ok())
        .and_then(|k| k.trim().parse::<u64>().ok());
    parse_robo3t(&json, key)
}

pub(crate) fn parse_robo3t(json: &str, key: Option<u64>) -> Result<Import, String> {
    let value: Value =
        serde_json::from_str(json).map_err(|e| format!("robo3t.json is not valid JSON: {e}"))?;
    let mut import = Import::new(Source::Robo3T);
    let secret = |o: &Value, plain: &str, encrypted: &str| {
        text(o, plain).or_else(|| simple_crypt(key?, &text(o, encrypted)?))
    };
    for c in value
        .get("connections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = text(c, "connectionName").unwrap_or_default();
        if flag(c, "isReplicaSet") {
            import.skipped.push(Skipped {
                name,
                reason: "it is a replica set, which is not supported yet".into(),
            });
            continue;
        }
        let cred = c
            .get("credentials")
            .and_then(Value::as_array)
            .and_then(|l| l.iter().find(|x| flag(x, "enabled")).or(l.first()))
            .cloned()
            .unwrap_or(Value::Null);
        let ssh = c.get("ssh").filter(|s| flag(s, "enabled")).and_then(|s| {
            let key_file = (text(s, "method").as_deref() == Some("publickey"))
                .then(|| text(s, "privateKeyFile"))
                .flatten();
            tunnel(
                text(s, "host"),
                port(s, "port"),
                text(s, "userName"),
                key_file,
                secret(s, "userPassword", "userPasswordEncrypted"),
            )
        });
        let fields = Fields {
            name: name.clone(),
            host: text(c, "serverHost").unwrap_or_default(),
            port: port(c, "serverPort"),
            user: text(&cred, "userName"),
            password: secret(&cred, "userPassword", "userPasswordEncrypted"),
            database: text(c, "defaultDatabase").or_else(|| text(&cred, "databaseName")),
            ssh,
            tls: flag(c, "sslEnabled").then_some(true),
            ..Fields::default()
        };
        let result = candidate(
            Product::MongoDb,
            fields,
            "Robo 3T's key file could not be read, so the password is not imported: enter it \
             the first time you connect.",
        );
        push(&mut import, name, result);
    }
    Ok(import)
}

fn push(import: &mut Import, name: String, result: Result<Candidate, String>) {
    match result {
        Ok(c) => import.candidates.push(c),
        Err(reason) => import.skipped.push(Skipped { name, reason }),
    }
}

/// Undo Qt's SimpleCrypt (version 3) with a 64-bit key. Compressed values
/// are not handled (passwords are too short for SimpleCrypt to compress).
pub(crate) fn simple_crypt(key: u64, stored: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(stored.trim())
        .ok()?;
    if bytes.first() != Some(&3) {
        return None;
    }
    let flags = *bytes.get(1)?;
    let parts = key.to_le_bytes();
    let mut last = 0u8;
    let mut plain: Vec<u8> = bytes[2..]
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let p = c ^ last ^ parts[i % 8];
            last = c;
            p
        })
        .collect();
    // A random byte, then a checksum (2 bytes) or a hash (20).
    plain.drain(..1.min(plain.len()));
    let skip = if flags & 0x02 != 0 {
        2
    } else if flags & 0x04 != 0 {
        20
    } else {
        0
    };
    if flags & 0x01 != 0 || plain.len() < skip {
        return None;
    }
    String::from_utf8(plain[skip..].to_vec()).ok()
}

pub fn read_redisinsight(path: &Path) -> Result<Import, String> {
    let rows = crate::beekeeper::rows(path, "database_instance")?;
    let mut import = Import::new(Source::RedisInsight);
    for row in &rows {
        let name = text(row, "name").unwrap_or_default();
        if text(row, "connectionType").as_deref() == Some("SENTINEL") {
            import.skipped.push(Skipped {
                name,
                reason: "it goes through Sentinel, which is not supported yet".into(),
            });
            continue;
        }
        let plain = matches!(text(row, "encryption").as_deref(), None | Some("PLAIN"));
        let fields = Fields {
            name: name.clone(),
            host: text(row, "host").unwrap_or_default(),
            port: port(row, "port"),
            user: text(row, "username").filter(|u| u != "default"),
            password: text(row, "password").filter(|_| plain),
            database: text(row, "db").filter(|d| d != "0"),
            tls: flag(row, "tls").then_some(true),
            ..Fields::default()
        };
        let why = if plain {
            "RedisInsight has no password saved for it."
        } else {
            "RedisInsight encrypts passwords with a key in the system keychain, so the \
             password is not imported: enter it the first time you connect."
        };
        let result = candidate(Product::Redis, fields, why);
        push(&mut import, name, result);
    }
    Ok(import)
}

pub fn parse_resp(json: &str) -> Result<Import, String> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| format!("connections.json is not valid JSON: {e}"))?;
    let list = value.as_array().ok_or("connections.json is not a list")?;
    let mut import = Import::new(Source::RespApp);
    let mut stack: Vec<&Value> = list.iter().rev().collect();
    while let Some(c) = stack.pop() {
        if text(c, "type").as_deref() == Some("group") {
            if let Some(inner) = c.get("connections").and_then(Value::as_array) {
                stack.extend(inner.iter().rev());
            }
            continue;
        }
        let name = text(c, "name").unwrap_or_default();
        let ssh = tunnel(
            text(c, "ssh_host"),
            port(c, "ssh_port"),
            text(c, "ssh_user"),
            text(c, "ssh_private_key_path"),
            text(c, "ssh_password"),
        );
        let fields = Fields {
            name: name.clone(),
            host: text(c, "host").unwrap_or_default(),
            port: port(c, "port"),
            user: text(c, "username"),
            password: text(c, "auth"),
            ssh,
            tls: flag(c, "ssl").then_some(true),
            ..Fields::default()
        };
        let result = candidate(
            Product::Redis,
            fields,
            "RESP.app has no password saved for it.",
        );
        push(&mut import, name, result);
    }
    Ok(import)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SimpleCrypt's own encryption (checksum flag, no compression).
    fn crypt(key: u64, text: &str) -> String {
        let mut data = vec![0x5a]; // the random byte
        data.extend([0, 0]); // checksum (not checked here)
        data.extend(text.bytes());
        let parts = key.to_le_bytes();
        let mut last = 0u8;
        for (i, b) in data.iter_mut().enumerate() {
            *b ^= last ^ parts[i % 8];
            last = *b;
        }
        let mut out = vec![3, 0x02];
        out.extend(data);
        base64::engine::general_purpose::STANDARD.encode(out)
    }

    #[test]
    fn robo3t_connections_with_encrypted_passwords() {
        let key = 0x1234_5678_9abc_def0;
        let json = serde_json::json!({"connections": [
            {"connectionName": "Atlas dev", "serverHost": "mongo.example.com", "serverPort": 27018,
             "defaultDatabase": "app", "credentials": [{"userName": "ana", "databaseName": "admin",
             "enabled": true, "userPasswordEncrypted": crypt(key, "s3cret")}],
             "ssh": {"enabled": true, "host": "gw", "port": 22, "userName": "ana", "method": "publickey",
             "privateKeyFile": "/home/ana/.ssh/id"}},
            {"connectionName": "RS", "serverHost": "h", "isReplicaSet": true}
        ]})
        .to_string();
        let import = parse_robo3t(&json, Some(key)).unwrap();
        assert_eq!(import.candidates.len(), 1);
        let c = &import.candidates[0].config;
        assert_eq!(
            (c.host.as_str(), c.port, c.user.as_deref()),
            ("mongo.example.com", Some(27018), Some("ana"))
        );
        assert_eq!(c.password.as_deref(), Some("s3cret"));
        assert_eq!(c.ssh.as_ref().unwrap().auth, rowlens_core::SshAuth::Key);
        assert_eq!(import.skipped[0].name, "RS");
        // A wrong key gives no password, never garbage.
        let import = parse_robo3t(&json, Some(1)).unwrap();
        assert!(import.candidates[0].config.password.as_deref() != Some("s3cret"));
    }

    #[test]
    fn redisinsight_takes_only_clear_passwords() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("redisinsight.db");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "create table database_instance(id text, name text, host text, port integer, db integer,
               username text, password text, tls integer, connectionType text, encryption text);
             insert into database_instance values ('1','Cache','redis.example.com',6380,2,'default','pw',1,'STANDALONE',null);
             insert into database_instance values ('2','Sessions','r2',6379,0,null,'enc','0','STANDALONE','KEYTAR');
             insert into database_instance values ('3','HA','r3',26379,0,null,null,0,'SENTINEL',null);",
        )
        .unwrap();
        drop(db);
        let import = read_redisinsight(&path).unwrap();
        assert_eq!(import.candidates.len(), 2);
        let a = &import.candidates[0].config;
        assert_eq!(
            (
                a.port,
                a.password.as_deref(),
                a.database.as_deref(),
                a.user.as_deref()
            ),
            (Some(6380), Some("pw"), Some("2"), None)
        );
        assert!(import.candidates[1].config.password.is_none());
        assert_eq!(import.skipped[0].name, "HA");
    }

    #[test]
    fn resp_connections_and_groups() {
        let json = r#"[
          {"name": "Local", "host": "127.0.0.1", "port": 6379, "auth": "pw"},
          {"type": "group", "name": "Work", "connections": [
            {"name": "Prod", "host": "10.0.0.9", "port": 6380, "ssh_host": "gw", "ssh_user": "ops", "ssh_port": 22}
          ]}
        ]"#;
        let import = parse_resp(json).unwrap();
        let names: Vec<_> = import
            .candidates
            .iter()
            .map(|c| c.config.name.as_str())
            .collect();
        assert_eq!(names, ["Local", "Prod"]);
        assert_eq!(import.candidates[0].config.password.as_deref(), Some("pw"));
        assert!(import.candidates[1].config.ssh.is_some());
    }
}
