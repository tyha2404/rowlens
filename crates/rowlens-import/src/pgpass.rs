//! PostgreSQL's own files: `~/.pgpass` (`host:port:database:user:password`,
//! the passwords are in it) and `~/.pg_service.conf` (named connections).

use rowlens_core::{ConnectionConfig, Product, SslMode};

use crate::{Candidate, Import, Skipped, Source};

/// `~/.pgpass`: one `host:port:database:user:password` per line; `*` matches
/// anything, and `\:` and `\\` escape a colon and a backslash.
pub fn parse_pgpass(text: &str) -> Import {
    let mut import = Import::new(Source::PgPass);
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = split_fields(line);
        if fields.len() != 5 {
            import.skipped.push(Skipped {
                name: "a line of the file".into(),
                reason: "it does not have five fields".into(),
            });
            continue;
        }
        let [host, port, database, user, password] = &fields[..] else {
            continue;
        };
        if host == "*" || host.is_empty() || host.starts_with('/') {
            // A rule for every host, or a Unix socket directory: not a
            // connection Rowlens can open.
            continue;
        }
        let mut config = ConnectionConfig::for_product(Product::Postgres);
        config.host = host.clone();
        config.port = port.parse().ok();
        config.database = Some(database.clone()).filter(|d| d != "*" && !d.is_empty());
        config.user = Some(user.clone()).filter(|u| u != "*" && !u.is_empty());
        config.password = Some(password.clone()).filter(|p| !p.is_empty());
        config.name = match &config.database {
            Some(db) => format!("{host}/{db}"),
            None => host.clone(),
        };
        config.remember_password = config.password.is_some();
        crate::jdbc::refine_product(&mut config, "");
        import.candidates.push(Candidate {
            config,
            notes: Vec::new(),
        });
    }
    import
}

fn split_fields(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    fields.last_mut().unwrap().push(next);
                }
            }
            ':' => fields.push(String::new()),
            c => fields.last_mut().unwrap().push(c),
        }
    }
    fields
}

/// `~/.pg_service.conf`: `[name]` sections with `host`, `port`, `dbname`,
/// `user`, `password` and `sslmode`.
pub fn parse_service(text: &str) -> Import {
    let mut import = Import::new(Source::PgService);
    let mut section: Option<(String, Vec<(String, String)>)> = None;
    let mut sections = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.extend(section.take());
            section = Some((name.trim().to_owned(), Vec::new()));
        } else if let Some((key, value)) = line.split_once('=')
            && let Some((_, pairs)) = section.as_mut()
        {
            pairs.push((key.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    sections.extend(section.take());

    for (name, pairs) in sections {
        let get = |key: &str| {
            pairs
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty())
        };
        let Some(host) = get("host").or_else(|| get("hostaddr")) else {
            import.skipped.push(Skipped {
                name,
                reason: "it has no host (a socket or a service-only entry)".into(),
            });
            continue;
        };
        let mut config = ConnectionConfig::for_product(Product::Postgres);
        config.name = name;
        config.host = host;
        config.port = get("port").and_then(|p| p.parse().ok());
        config.database = get("dbname");
        config.user = get("user");
        config.password = get("password");
        if let Some(mode) = get("sslmode").and_then(|m| SslMode::parse(&m)) {
            config.ssl_mode = mode;
        }
        config.ssl_root_cert = get("sslrootcert").map(Into::into);
        config.remember_password = config.password.is_some();
        crate::jdbc::refine_product(&mut config, "");
        import.candidates.push(Candidate {
            config,
            notes: Vec::new(),
        });
    }
    import
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pgpass_lines_with_wildcards_comments_and_escapes() {
        let import = parse_pgpass(
            "# comment\n\
             db.example.com:5432:shop:ana:s3cret\n\
             *:*:*:*:forall\n\
             pg.internal:*:*:bob:pa\\:ss\\\\word\n\
             /var/run/postgresql:*:*:*:viasocket\n\
             broken:line\n",
        );
        assert_eq!(import.candidates.len(), 2);
        let a = &import.candidates[0].config;
        assert_eq!(
            (a.host.as_str(), a.port, a.database.as_deref()),
            ("db.example.com", Some(5432), Some("shop"))
        );
        assert_eq!(
            (a.user.as_deref(), a.password.as_deref()),
            (Some("ana"), Some("s3cret"))
        );
        assert!(a.remember_password);
        let b = &import.candidates[1].config;
        assert_eq!((b.port, b.database.clone()), (None, None));
        assert_eq!(b.password.as_deref(), Some("pa:ss\\word"));
        assert_eq!(import.skipped.len(), 1);
    }

    #[test]
    fn service_file_sections() {
        let import = parse_service(
            "[shop]\nhost=db.example.com\nport=6432\ndbname=shop\nuser=ana\nsslmode=require\n\n\
             [local]\nhost=\n\n[ro]\nhostaddr=10.0.0.5\ndbname=app\n",
        );
        assert_eq!(import.candidates.len(), 2);
        let shop = &import.candidates[0].config;
        assert_eq!(
            (shop.name.as_str(), shop.port, shop.ssl_mode),
            ("shop", Some(6432), SslMode::Require)
        );
        assert_eq!(import.candidates[1].config.host, "10.0.0.5");
        assert_eq!(import.skipped.len(), 1);
    }
}
