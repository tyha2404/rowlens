//! Sequel Ace and Sequel Pro (macOS, MySQL): `Favorites.plist`. Favorites
//! sit in `Favorites Root` → `Children`, groups nest further. Passwords are
//! in the keychain.

use plist::{Dictionary, Value};
use rowlens_core::Product;

use crate::util::{Fields, candidate, tunnel};
use crate::{Import, Skipped, Source};

pub fn parse(bytes: &[u8], source: Source) -> Result<Import, String> {
    let value = Value::from_reader(std::io::Cursor::new(bytes))
        .map_err(|e| format!("Favorites.plist is not a property list: {e}"))?;
    let root = value
        .as_dictionary()
        .and_then(|d| d.get("Favorites Root"))
        .and_then(Value::as_dictionary)
        .ok_or("Favorites.plist has no favorites")?;
    let mut import = Import::new(source);
    walk(root, &mut import, source);
    Ok(import)
}

fn walk(node: &Dictionary, import: &mut Import, source: Source) {
    for child in node
        .get("Children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_dictionary)
    {
        if child.contains_key("Children") {
            walk(child, import, source);
            continue;
        }
        let name = text(child, "name").unwrap_or_default();
        match favorite(child, &name, source) {
            Ok(c) => import.candidates.push(c),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
}

fn favorite(d: &Dictionary, name: &str, source: Source) -> Result<crate::Candidate, String> {
    let kind = text(d, "type")
        .and_then(|t| t.parse::<i64>().ok())
        .unwrap_or(0);
    let ssh = match kind {
        0 => None,
        1 => return Err("it connects through a socket, not a host".into()),
        2 => tunnel(
            text(d, "sshHost"),
            text(d, "sshPort").and_then(|p| p.parse().ok()),
            text(d, "sshUser"),
            (text(d, "sshKeyLocationEnabled").as_deref() == Some("1"))
                .then(|| text(d, "sshKeyLocation"))
                .flatten(),
            None,
        ),
        _ => return Err("it signs in with AWS IAM, which is not supported yet".into()),
    };
    let fields = Fields {
        name: name.to_owned(),
        host: text(d, "host").unwrap_or_default(),
        port: text(d, "port").and_then(|p| p.trim().parse().ok()),
        user: text(d, "user"),
        database: text(d, "database"),
        ssh,
        tls: (text(d, "useSSL").as_deref() == Some("1")).then_some(true),
        ..Fields::default()
    };
    let why = format!(
        "{} keeps passwords in the keychain, so the password is not imported: enter it \
         the first time you connect.",
        source.name()
    );
    candidate(Product::MySql, fields, &why)
}

/// Strings, numbers and booleans (as `1`/`0`) alike.
fn text(d: &Dictionary, key: &str) -> Option<String> {
    match d.get(key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Integer(i) => i.as_signed().map(|n| n.to_string()),
        Value::Boolean(b) => Some(if *b { "1" } else { "0" }.into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(pairs: &[(&str, Value)]) -> Value {
        let mut d = Dictionary::new();
        for (k, v) in pairs {
            d.insert((*k).to_owned(), v.clone());
        }
        Value::Dictionary(d)
    }

    #[test]
    fn favorites_and_groups_are_flattened() {
        let s = |v: &str| Value::String(v.into());
        let i = |v: i64| Value::Integer(v.into());
        let fav = dict(&[
            ("name", s("Shop")),
            ("host", s("db.example.com")),
            ("port", s("3307")),
            ("user", s("ana")),
            ("database", s("shop")),
            ("type", i(0)),
        ]);
        let ssh = dict(&[
            ("name", s("Prod")),
            ("host", s("10.0.0.2")),
            ("user", s("app")),
            ("type", i(2)),
            ("sshHost", s("gw.example.com")),
            ("sshUser", s("ops")),
            ("sshPort", s("2222")),
        ]);
        let sock = dict(&[("name", s("Sock")), ("type", i(1))]);
        let group = dict(&[
            ("Name", s("Work")),
            ("Children", Value::Array(vec![ssh, sock])),
        ]);
        let root = dict(&[(
            "Favorites Root",
            dict(&[("Children", Value::Array(vec![fav, group]))]),
        )]);
        let mut bytes = Vec::new();
        root.to_writer_xml(&mut bytes).unwrap();

        let import = parse(&bytes, Source::SequelAce).unwrap();
        assert_eq!(import.candidates.len(), 2);
        let shop = &import.candidates[0].config;
        assert_eq!(
            (shop.host.as_str(), shop.port, shop.database.as_deref()),
            ("db.example.com", Some(3307), Some("shop"))
        );
        let prod = &import.candidates[1].config;
        assert_eq!(prod.ssh.as_ref().unwrap().port, 2222);
        assert_eq!(import.skipped[0].name, "Sock");
        assert!(import.candidates[0].notes[0].starts_with("Sequel Ace"));
    }
}
