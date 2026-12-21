//! HeidiSQL's `portable_settings.txt` (the portable build; the installed
//! one keeps its sessions in the Windows registry, which cannot be read
//! from here). Lines are `Servers\[folders\]Session\Name<|||>type<|||>value`.
//! Passwords are obfuscated, not encrypted, and come across.

use std::collections::BTreeMap;

use rowlens_core::Product;

use crate::util::{Fields, candidate, tunnel};
use crate::{Import, Skipped, Source};

pub fn parse(text: &str) -> Import {
    let mut sessions: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, "<|||>");
        let (Some(path), Some(_), Some(value)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let Some(rest) = path.strip_prefix("Servers\\") else {
            continue;
        };
        let Some((session, name)) = rest.rsplit_once('\\') else {
            continue;
        };
        let value = value.replace("<{{{>", "\r").replace("<}}}>", "\n");
        sessions
            .entry(session.to_owned())
            .or_default()
            .insert(name.to_owned(), value);
    }
    let mut import = Import::new(Source::HeidiSql);
    for (path, v) in &sessions {
        // A folder holds sessions; it is not one.
        if v.contains_key("Folder") || !v.contains_key("NetType") {
            continue;
        }
        let name = path.rsplit('\\').next().unwrap_or(path).to_owned();
        let get = |k: &str| v.get(k).cloned().filter(|s| !s.is_empty());
        let net: i64 = get("NetType").and_then(|n| n.parse().ok()).unwrap_or(-1);
        let (product, ssh_mode) = match net {
            0 => (Product::MySql, false),
            2 => (Product::MySql, true),
            4 => (Product::SqlServer, false),
            8 => (Product::Postgres, false),
            9 => (Product::Postgres, true),
            10 => (Product::Sqlite, false),
            1 | 3 => {
                import.skipped.push(Skipped {
                    name,
                    reason: "it connects through a named pipe, not a host".into(),
                });
                continue;
            }
            _ => {
                import.skipped.push(Skipped {
                    name,
                    reason: "its kind of database is not supported yet".into(),
                });
                continue;
            }
        };
        if product == Product::SqlServer && get("WindowsAuth").as_deref() == Some("1") {
            import.skipped.push(Skipped {
                name,
                reason: "it signs in with Windows authentication".into(),
            });
            continue;
        }
        let ssh = (ssh_mode || get("SSHtunnelActive").as_deref() == Some("1"))
            .then(|| {
                tunnel(
                    get("SSHtunnelHost"),
                    get("SSHtunnelHostPort").and_then(|p| p.parse().ok()),
                    get("SSHtunnelUser"),
                    get("SSHtunnelPrivateKey"),
                    get("SSHtunnelPassword").and_then(|p| decode_password(&p)),
                )
            })
            .flatten();
        let fields = Fields {
            name: name.clone(),
            host: get("Host").unwrap_or_default(),
            file: get("Host"),
            port: get("Port").and_then(|p| p.parse().ok()),
            user: get("User"),
            password: get("Password").and_then(|p| decode_password(&p)),
            // `Databases` lists the ones to show (`;`-separated): the first is the default.
            database: get("Databases").and_then(|d| d.split(';').next().map(str::to_owned)),
            ssh,
            ..Fields::default()
        };
        match candidate(product, fields, "HeidiSQL has no password saved for it.") {
            Ok(c) => import.candidates.push(c),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
    import
}

/// HeidiSQL's password obfuscation: hex codes shifted by the salt digit at
/// the end (two hex digits a character; four when a second `0` marks the
/// Unicode form).
pub(crate) fn decode_password(s: &str) -> Option<String> {
    let s = s.trim();
    let salt = s.chars().last()?.to_digit(10)? as i64;
    let body = &s[..s.len() - 1];
    if salt == 0 {
        let salt = body.chars().last()?.to_digit(10)? as i64;
        let hex = &body[..body.len() - 1];
        if !hex.len().is_multiple_of(4) {
            return None;
        }
        return (0..hex.len())
            .step_by(4)
            .map(|i| {
                let mut v = i64::from_str_radix(hex.get(i..i + 4)?, 16).ok()? - salt;
                if v < 0 {
                    v += 65536;
                }
                char::from_u32(v as u32)
            })
            .collect();
    }
    if !body.len().is_multiple_of(2) {
        return None;
    }
    (0..body.len())
        .step_by(2)
        .map(|i| {
            let mut v = i64::from_str_radix(body.get(i..i + 2)?, 16).ok()? - salt;
            if v < 0 {
                v += 255;
            }
            Some(v as u8 as char)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obfuscate(text: &str, salt: u8) -> String {
        let mut s: String = text.bytes().map(|b| format!("{:02X}", b + salt)).collect();
        s.push((b'0' + salt) as char);
        s
    }

    #[test]
    fn passwords_are_unshifted() {
        assert_eq!(
            decode_password(&obfuscate("s3cret", 4)).as_deref(),
            Some("s3cret")
        );
        // Unicode form: 4 hex digits a character, salt 3, then the 0 marker.
        let uni: String = "pé"
            .chars()
            .map(|c| format!("{:04X}", c as u32 + 3))
            .collect::<String>()
            + "30";
        assert_eq!(decode_password(&uni).as_deref(), Some("pé"));
        assert_eq!(decode_password(""), None);
    }

    #[test]
    fn sessions_and_folders() {
        let text = format!(
            "Servers\\Work\\Folder<|||>3<|||>1\r\n\
             Servers\\Work\\Shop\\Host<|||>1<|||>db.example.com\r\n\
             Servers\\Work\\Shop\\NetType<|||>3<|||>0\r\n\
             Servers\\Work\\Shop\\Port<|||>3<|||>3307\r\n\
             Servers\\Work\\Shop\\User<|||>1<|||>ana\r\n\
             Servers\\Work\\Shop\\Password<|||>1<|||>{}\r\n\
             Servers\\Work\\Shop\\Databases<|||>1<|||>shop;logs\r\n\
             Servers\\PG\\Host<|||>1<|||>pg.example.com\r\n\
             Servers\\PG\\NetType<|||>3<|||>9\r\n\
             Servers\\PG\\SSHtunnelHost<|||>1<|||>gw\r\n\
             Servers\\PG\\SSHtunnelHostPort<|||>3<|||>2222\r\n\
             Servers\\Pipe\\NetType<|||>3<|||>1\r\n\
             LastUpdatecheck<|||>3<|||>1\r\n",
            obfuscate("s3cret", 2)
        );
        let import = parse(&text);
        assert_eq!(import.source, Source::HeidiSql);
        assert_eq!(import.candidates.len(), 2, "{:?}", import.skipped);
        let pg = &import.candidates[0].config;
        assert_eq!(
            (pg.name.as_str(), pg.ssh.as_ref().unwrap().port),
            ("PG", 2222)
        );
        let shop = &import.candidates[1].config;
        assert_eq!(
            (
                shop.port,
                shop.password.as_deref(),
                shop.database.as_deref()
            ),
            (Some(3307), Some("s3cret"), Some("shop"))
        );
        assert_eq!(import.skipped[0].name, "Pipe");
    }
}
