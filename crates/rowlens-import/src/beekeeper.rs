//! Beekeeper Studio: the `saved_connection` table of its `app.db` (SQLite).
//! Passwords are encrypted with the npm `simple-encryptor`, keyed by the
//! `encryptionKey` in the `.key` file next to it (itself encrypted with a
//! key built into the app).

use std::path::Path;

use rusqlite::types::ValueRef;
use serde_json::{Map, Value};

use crate::util::{Fields, candidate, flag, port, product_named, simple_decrypt, text, tunnel};
use crate::{Import, Skipped, Source};

/// The key Beekeeper encrypts its `.key` file with (`encryption_key.ts`).
const OUTER_KEY: &str = "38782F413F442A472D4B6150645367566B59703373367639792442264529482B";

/// The key of the encrypted columns: in `.key` next to the database.
pub(crate) fn file_key(dir: &Path, outer: &str) -> Option<String> {
    let stored = std::fs::read_to_string(dir.join(".key")).ok()?;
    let json = simple_decrypt(outer, &stored)?;
    let value: Value = serde_json::from_str(&json).ok()?;
    text(&value, "encryptionKey")
}

/// The rows of `table`, as JSON objects keyed by column name (columns differ
/// between versions of the app).
pub(crate) fn rows(path: &Path, table: &str) -> Result<Vec<Value>, String> {
    let db = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut stmt = db
        .prepare(&format!("SELECT * FROM \"{table}\""))
        .map_err(|_| format!("{} has no {table} table", path.display()))?;
    let names: Vec<String> = stmt.column_names().map(str::to_owned).collect();
    let mut out = Vec::new();
    let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let mut map = Map::new();
        for (i, name) in names.iter().enumerate() {
            let v = match row.get_ref(i).map_err(|e| e.to_string())? {
                ValueRef::Null | ValueRef::Blob(_) => Value::Null,
                ValueRef::Integer(n) => Value::Number(n.into()),
                ValueRef::Real(f) => {
                    serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)
                }
                ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
            };
            map.insert(name.clone(), v);
        }
        out.push(Value::Object(map));
    }
    Ok(out)
}

pub fn read(path: &Path) -> Result<Import, String> {
    let key = path.parent().and_then(|dir| file_key(dir, OUTER_KEY));
    Ok(parse_rows(&rows(path, "saved_connection")?, key.as_deref()))
}

pub(crate) fn parse_rows(rows: &[Value], key: Option<&str>) -> Import {
    let mut import = Import::new(Source::Beekeeper);
    let secret = |row: &Value, column: &str| {
        let stored = text(row, column)?;
        simple_decrypt(key?, &stored)
    };
    for row in rows {
        let name = text(row, "name").unwrap_or_default();
        let kind = text(row, "connectionType").unwrap_or_default();
        let Some(product) = product_named(&kind) else {
            import.skipped.push(Skipped {
                name,
                reason: format!("{kind} is not supported yet"),
            });
            continue;
        };
        if flag(row, "socketPathEnabled") {
            import.skipped.push(Skipped {
                name,
                reason: "it connects through a socket, not a host".into(),
            });
            continue;
        }
        let ssh = flag(row, "sshEnabled")
            .then(|| {
                let keyfile = (text(row, "sshMode").as_deref() == Some("keyfile"))
                    .then(|| text(row, "sshKeyfile"))
                    .flatten();
                tunnel(
                    text(row, "sshHost"),
                    port(row, "sshPort"),
                    text(row, "sshUsername"),
                    keyfile,
                    secret(row, "sshPassword"),
                )
            })
            .flatten();
        let fields = Fields {
            name: name.clone(),
            host: text(row, "host").unwrap_or_default(),
            port: port(row, "port"),
            user: text(row, "username"),
            password: secret(row, "password"),
            database: text(row, "defaultDatabase"),
            file: text(row, "defaultDatabase"),
            ssh,
            tls: flag(row, "ssl").then_some(true),
            read_only: flag(row, "readOnlyMode"),
        };
        let why = if key.is_none() {
            "Beekeeper Studio's key file could not be read, so the password is not imported: \
             enter it the first time you connect."
        } else {
            "Beekeeper Studio did not save its password: enter it the first time you connect."
        };
        match candidate(product, fields, why) {
            Ok(c) => import.candidates.push(c),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
    import
}

#[cfg(test)]
pub(crate) mod tests {
    use rowlens_core::Product;

    use super::*;

    /// `simple-encryptor` output for `value` (JSON-encoded first), for the tests.
    pub(crate) fn encrypt(key: &str, value: &Value) -> String {
        use aes::Aes256;
        use base64::Engine as _;
        use cbc::cipher::block_padding::Pkcs7;
        use cbc::cipher::{BlockEncryptMut, KeyIvInit};
        use sha2::Digest as _;
        let k = sha2::Sha256::digest(key.as_bytes());
        let iv = [9u8; 16];
        let plain = value.to_string().into_bytes();
        let mut buf = plain.clone();
        buf.resize(plain.len() + 16, 0);
        let ct = cbc::Encryptor::<Aes256>::new_from_slices(&k, &iv)
            .unwrap()
            .encrypt_padded_mut::<Pkcs7>(&mut buf, plain.len())
            .unwrap()
            .to_vec();
        let iv_hex: String = iv.iter().map(|b| format!("{b:02x}")).collect();
        format!(
            "{}{iv_hex}{}",
            "0".repeat(64),
            base64::engine::general_purpose::STANDARD.encode(ct)
        )
    }

    #[test]
    fn reads_the_app_database_and_decrypts_passwords() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let inner = "a1b2c3";
        std::fs::write(
            dir.path().join(".key"),
            encrypt(OUTER_KEY, &serde_json::json!({"encryptionKey": inner})),
        )
        .unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "create table saved_connection(id integer, name text, connectionType text, host text,
               port integer, username text, defaultDatabase text, password text, ssl integer,
               sshEnabled integer, sshHost text, sshPort integer, sshUsername text, sshMode text,
               sshKeyfile text, socketPathEnabled integer, readOnlyMode integer)",
        )
        .unwrap();
        let pw = encrypt(inner, &Value::String("s3cret".into()));
        db.execute(
            "insert into saved_connection values (1,'Shop','postgresql','pg.example.com',5433,'ana','shop',?1,1,1,'gw',22,'ana','keyfile','/home/ana/.ssh/id',0,1)",
            [&pw],
        )
        .unwrap();
        db.execute_batch(
            "insert into saved_connection values (2,'Local','sqlite',null,null,null,'/tmp/x.db',null,0,0,null,null,null,null,null,0,0);
             insert into saved_connection values (3,'Ora','oracle','o',1521,'u',null,null,0,0,null,null,null,null,null,0,0);",
        )
        .unwrap();
        drop(db);

        let import = read(&path).unwrap();
        assert_eq!(import.source, Source::Beekeeper);
        assert_eq!(import.candidates.len(), 2);
        let pg = &import.candidates[0].config;
        assert_eq!(
            (pg.host.as_str(), pg.port, pg.password.as_deref()),
            ("pg.example.com", Some(5433), Some("s3cret"))
        );
        assert!(pg.read_only);
        assert_eq!(pg.ssh.as_ref().unwrap().auth, rowlens_core::SshAuth::Key);
        let lite = &import.candidates[1].config;
        assert_eq!(
            (lite.product(), lite.database.as_deref()),
            (Product::Sqlite, Some("/tmp/x.db"))
        );
        assert_eq!(import.skipped[0].name, "Ora");
    }
}
