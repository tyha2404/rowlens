//! Valentina Studio: `BookmarksAndRecents.conf` (Qt settings, INI) in
//! `ParadigmaSoft/VStudio` of the config folder. Each bookmark list is a
//! `@ByteArray(…)` of Qt's binary JSON: a list of `{name, properties, data}`,
//! where `data` is base64 of a serialised `QByteArray` holding another binary
//! JSON document with the fields (`url` is the host). Passwords are kept
//! there in clear text when the person let Valentina save them.
//!
//! The file also holds the recent queries and can be very large: it is read
//! line by line and only the bookmark lines are decoded.

use std::io::{BufRead, BufReader};
use std::path::Path;

use base64::Engine as _;
use rowlens_core::Product;
use serde_json::{Map, Number, Value};

use crate::util::{Fields, candidate, flag, port, product_named, text, tunnel};
use crate::{Import, Skipped, Source};

pub fn read(path: &Path) -> Result<Import, String> {
    let file =
        std::fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_lines(BufReader::new(file))
}

pub(crate) fn parse_lines(reader: impl BufRead) -> Result<Import, String> {
    let mut import = Import::new(Source::Valentina);
    let mut lists = 0;
    for line in reader.split(b'\n') {
        let line = line.map_err(|e| e.to_string())?;
        let Some(eq) = line.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key = String::from_utf8_lossy(&line[..eq]);
        let key = key.trim();
        // The main list, and one per workspace (`Workspaces\{…}\Bookmarks`).
        if key != "Bookmarks" && !key.ends_with("\\Bookmarks") {
            continue;
        }
        lists += 1;
        let value = String::from_utf8_lossy(&line[eq + 1..]);
        let Some(bytes) = byte_array(value.trim()) else {
            continue;
        };
        let Some(Value::Array(items)) = binary_json(&bytes) else {
            continue;
        };
        for item in &items {
            let name = text(item, "name").unwrap_or_default();
            match bookmark(item, &name) {
                Ok(c) => import.candidates.push(c),
                Err(reason) => import.skipped.push(Skipped { name, reason }),
            }
        }
    }
    if lists == 0 {
        return Err("This Valentina Studio file has no bookmarks.".into());
    }
    Ok(import)
}

fn bookmark(item: &Value, name: &str) -> Result<crate::Candidate, String> {
    // "Connection Factory" names the kind ("PostgreSQL Server").
    let factory = item
        .get("properties")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
        .find(|p| p.first().and_then(Value::as_str) == Some("Connection Factory"))
        .and_then(|p| p.get(1))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let data = text(item, "data").ok_or("it has no connection data")?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| "its connection data cannot be read")?;
    let start = raw
        .windows(4)
        .position(|w| w == b"qbjs")
        .ok_or("its connection data cannot be read")?;
    let d = binary_json(&raw[start..]).ok_or("its connection data cannot be read")?;

    let product = product_named(&factory)
        .or(match d.get("factory").and_then(Value::as_i64) {
            Some(2) => Some(Product::SqlServer),
            Some(4) => Some(Product::MySql),
            Some(16) => Some(Product::Postgres),
            Some(512) => Some(Product::MongoDb),
            _ => None,
        })
        .ok_or_else(|| {
            if factory.is_empty() {
                "its kind of database is not supported yet".to_owned()
            } else {
                format!("{factory} is not supported yet")
            }
        })?;
    let host = text(&d, "url").unwrap_or_default();
    let ssl_mode = text(&d, "sslMode").unwrap_or_default().to_ascii_lowercase();
    let fields = Fields {
        name: text(&d, "name").unwrap_or_else(|| name.to_owned()),
        file: (product == Product::Sqlite).then(|| host.clone()),
        host,
        port: port(&d, "port"),
        user: text(&d, "user"),
        password: text(&d, "password"),
        database: text(&d, "database"),
        ssh: tunnel(
            text(&d, "sshHost"),
            port(&d, "sshPort"),
            text(&d, "sshUser"),
            text(&d, "sshKey"),
            text(&d, "sshPassword"),
        ),
        tls: if flag(&d, "useSSL") || (!ssl_mode.is_empty() && ssl_mode != "disable") {
            Some(true)
        } else {
            None
        },
        read_only: false,
    };
    candidate(
        product,
        fields,
        "Valentina Studio did not save its password: enter it the first time you connect.",
    )
}

/// The bytes of a Qt settings value `@ByteArray(…)`, with its escapes undone
/// (`\xHH`, octal `\0`, `\t`, `\"`…). The value may be in quotes.
pub(crate) fn byte_array(value: &str) -> Option<Vec<u8>> {
    let value = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value);
    let inner = value.strip_prefix("@ByteArray(")?.strip_suffix(')')?;
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' || i + 1 == bytes.len() {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        let next = bytes[i + 1];
        i += 2;
        match next {
            // Hex digits run as long as they go (Qt's own rule).
            b'x' => {
                let mut v: u32 = 0;
                while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                    v = (v << 4) | (bytes[i] as char).to_digit(16)?;
                    i += 1;
                }
                out.push(v as u8);
            }
            b'0'..=b'7' => {
                let mut v = u32::from(next - b'0');
                let mut n = 1;
                while n < 3 && i < bytes.len() && (b'0'..=b'7').contains(&bytes[i]) {
                    v = v * 8 + u32::from(bytes[i] - b'0');
                    i += 1;
                    n += 1;
                }
                out.push(v as u8);
            }
            b'a' => out.push(7),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(11),
            other => out.push(other),
        }
    }
    Some(out)
}

/// A Qt 5 binary JSON document (`qbjs`, version 1) as a JSON value.
pub(crate) fn binary_json(bytes: &[u8]) -> Option<Value> {
    if bytes.get(..4)? != b"qbjs" {
        return None;
    }
    container(bytes, 8, 0)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

/// The object or array whose header starts at `base`. Offsets inside are
/// relative to it.
fn container(b: &[u8], base: usize, depth: usize) -> Option<Value> {
    if depth > 32 {
        return None;
    }
    let header = u32_at(b, base + 4)?;
    let is_object = header & 1 == 1;
    let len = (header >> 1) as usize;
    let table = base + u32_at(b, base + 8)? as usize;
    if len > b.len() / 4 {
        return None;
    }
    if is_object {
        let mut map = Map::new();
        for i in 0..len {
            let entry = base + u32_at(b, table + 4 * i)? as usize;
            let v = u32_at(b, entry)?;
            let latin_key = (v >> 4) & 1 == 1;
            let key = string(b, entry + 4, latin_key)?;
            map.insert(key, value(b, base, v, depth)?);
        }
        Some(Value::Object(map))
    } else {
        (0..len)
            .map(|i| value(b, base, u32_at(b, table + 4 * i)?, depth))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array)
    }
}

/// A Latin-1 string (`u16` length) or a UTF-16 one (`u32` length) at `at`.
fn string(b: &[u8], at: usize, latin: bool) -> Option<String> {
    if latin {
        let n = u16_at(b, at)? as usize;
        Some(
            b.get(at + 2..at + 2 + n)?
                .iter()
                .map(|&c| c as char)
                .collect(),
        )
    } else {
        let n = u32_at(b, at)? as usize;
        let units: Vec<u16> = b
            .get(at + 4..at + 4 + 2 * n)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }
}

/// One value: `type` in bits 0–2, an inline-or-Latin-1 flag in bit 3, the
/// payload (or its offset from `base`) in bits 5–31.
fn value(b: &[u8], base: usize, v: u32, depth: usize) -> Option<Value> {
    let inline = (v >> 3) & 1 == 1;
    let payload = v >> 5;
    Some(match v & 7 {
        0 => Value::Null,
        1 => Value::Bool(payload != 0),
        2 if inline => {
            // A 27-bit signed integer.
            let n = ((payload << 5) as i32) >> 5;
            Value::Number(n.into())
        }
        2 => {
            let at = base + payload as usize;
            let d = f64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?);
            if d.fract() == 0.0 && d.abs() < 1e15 {
                Value::Number((d as i64).into())
            } else {
                Number::from_f64(d).map_or(Value::Null, Value::Number)
            }
        }
        3 => Value::String(string(b, base + payload as usize, inline)?),
        4 | 5 => container(b, base + payload as usize, depth + 1)?,
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Writes Qt binary JSON (the subset Valentina uses), for the tests.
    pub(crate) fn encode(value: &Value) -> Vec<u8> {
        let mut out = b"qbjs".to_vec();
        out.extend(1u32.to_le_bytes());
        out.extend(container_bytes(value));
        out
    }

    fn latin(s: &str) -> Vec<u8> {
        let mut b = (s.len() as u16).to_le_bytes().to_vec();
        b.extend(s.bytes());
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        b
    }

    /// `(value word, data placed after the header)`, the data's offset given.
    fn encode_value(v: &Value, at: u32) -> (u32, Vec<u8>) {
        match v {
            Value::Null => (0, vec![]),
            Value::Bool(x) => (1 | (u32::from(*x) << 5), vec![]),
            Value::Number(n) => (2 | 8 | ((n.as_i64().unwrap() as u32) << 5), vec![]),
            Value::String(s) => (3 | 8 | (at << 5), latin(s)),
            Value::Array(_) | Value::Object(_) => {
                let t = if v.is_array() { 4 } else { 5 };
                (t | (at << 5), container_bytes(v))
            }
        }
    }

    fn container_bytes(v: &Value) -> Vec<u8> {
        let mut data: Vec<u8> = Vec::new();
        let mut table: Vec<u32> = Vec::new();
        let header = 12u32;
        match v {
            Value::Object(map) => {
                for (k, val) in map {
                    let entry_at = header + data.len() as u32;
                    let key = latin(k);
                    let payload_at = entry_at + 4 + key.len() as u32;
                    let (word, payload) = encode_value(val, payload_at);
                    data.extend((word | (1 << 4)).to_le_bytes());
                    data.extend(key);
                    data.extend(payload);
                    table.push(entry_at);
                }
            }
            Value::Array(items) => {
                for val in items {
                    let (word, payload) = encode_value(val, header + data.len() as u32);
                    data.extend(payload);
                    table.push(word);
                }
            }
            _ => unreachable!(),
        }
        let table_at = header + data.len() as u32;
        let size = table_at + 4 * table.len() as u32;
        let mut out = size.to_le_bytes().to_vec();
        out.extend((u32::from(v.is_object()) | ((table.len() as u32) << 1)).to_le_bytes());
        out.extend(table_at.to_le_bytes());
        out.extend(data);
        for t in table {
            out.extend(t.to_le_bytes());
        }
        out
    }

    /// `@ByteArray(…)` with Qt's escapes.
    fn qt_value(bytes: &[u8]) -> String {
        let mut s = String::from("\"@ByteArray(");
        // After `\xHH` a hex digit is escaped too (as Qt does), or it would
        // run into the escape.
        let mut after_hex = false;
        for &b in bytes {
            let hex_digit = (b as char).is_ascii_hexdigit();
            match b {
                b'"' => s.push_str("\\\""),
                b'\\' => s.push_str("\\\\"),
                0x20..=0x7e if !(after_hex && hex_digit) => s.push(b as char),
                _ => {
                    s.push_str(&format!("\\x{b:x}"));
                    after_hex = true;
                    continue;
                }
            }
            after_hex = false;
        }
        s.push_str(")\"");
        s
    }

    fn bookmark_entry(factory: &str, data: Value) -> Value {
        let inner = encode(&data);
        let mut stream = 12u32.to_be_bytes().to_vec();
        stream.push(0);
        stream.extend((inner.len() as u32).to_be_bytes());
        stream.extend(inner);
        serde_json::json!({
            "name": data["name"],
            "data": base64::engine::general_purpose::STANDARD.encode(stream),
            "properties": [["Name", data["name"], 1, "Object"], ["Connection Factory", factory, 1, "Information"]],
            "tip": "",
        })
    }

    #[test]
    fn qt_byte_arrays_unescape() {
        // `\x61` stops at `t` (not a hex digit): "data".
        assert_eq!(
            byte_array(r#""@ByteArray(qbjs\x1\0\0\0\x64\x61ta\t\"q\")""#).unwrap(),
            b"qbjs\x01\0\0\0data\t\"q\"".to_vec()
        );
        assert_eq!(byte_array("@ByteArray()").unwrap(), Vec::<u8>::new());
        assert!(byte_array("plain").is_none());
    }

    #[test]
    fn binary_json_round_trip() {
        let v = serde_json::json!({"a": "x", "n": 5432, "neg": -3, "b": true, "l": [1, "two", {"k": null}]});
        assert_eq!(binary_json(&encode(&v)).unwrap(), v);
        assert!(
            binary_json(b"qbjs\x01\0\0\0\xff\xff").is_none(),
            "truncated"
        );
        assert!(binary_json(b"nope").is_none());
    }

    #[test]
    fn bookmarks_become_connections_with_their_passwords() {
        let list = serde_json::json!([
            bookmark_entry(
                "PostgreSQL Server",
                serde_json::json!({
                    "name": "Reports", "url": "pg.example.com", "port": 6432, "user": "ana",
                    "password": "s3cret", "passwordsSaved": true, "database": "shop",
                    "sslMode": "require", "sshHost": "gw.example.com", "sshPort": 2222,
                    "sshUser": "ana", "sshKey": "", "sshPassword": "", "factory": 16
                })
            ),
            bookmark_entry(
                "MSSQL Server",
                serde_json::json!({
                    "name": "Billing", "url": "sql.example.com", "port": 1433, "user": "sa",
                    "password": "", "database": "", "factory": 2
                })
            ),
            bookmark_entry(
                "Valentina Server",
                serde_json::json!({"name": "V", "url": "h", "factory": 1})
            ),
        ]);
        let file = format!(
            "[RecentsLists]\nBookmarks={}\nRecentQueries=@ByteArray()\nSQLiteDB=@ByteArray()\n",
            qt_value(&encode(&list))
        );
        let import = parse_lines(file.as_bytes()).unwrap();
        assert_eq!(import.source, Source::Valentina);
        assert_eq!(import.candidates.len(), 2);
        let pg = &import.candidates[0].config;
        assert_eq!(pg.product(), Product::Postgres);
        assert_eq!(
            (pg.name.as_str(), pg.host.as_str(), pg.port),
            ("Reports", "pg.example.com", Some(6432))
        );
        assert_eq!(
            (pg.user.as_deref(), pg.database.as_deref()),
            (Some("ana"), Some("shop"))
        );
        assert_eq!(pg.password.as_deref(), Some("s3cret"));
        assert!(pg.remember_password);
        assert_eq!(pg.ssl_mode, rowlens_core::SslMode::Require);
        let ssh = pg.ssh.as_ref().unwrap();
        assert_eq!((ssh.host.as_str(), ssh.port), ("gw.example.com", 2222));
        let ms = &import.candidates[1];
        assert_eq!(ms.config.product(), Product::SqlServer);
        assert!(ms.notes[0].contains("password"));
        assert_eq!(
            import.skipped[0].reason,
            "Valentina Server is not supported yet"
        );
    }

    #[test]
    fn a_file_without_bookmarks_is_an_error() {
        assert!(parse_lines(&b"[General]\nx=1\n"[..]).is_err());
    }
}
