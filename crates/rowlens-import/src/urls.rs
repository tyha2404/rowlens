//! A list of connection URLs, one per line: `postgres://…`, `mysql://…` or
//! `jdbc:…`. Blank lines and lines starting with `#` or `//` are skipped.

use rowlens_core::ConnectionConfig;

use crate::jdbc::from_jdbc;
use crate::{Candidate, Import, Skipped, Source};

pub fn parse(text: &str) -> Import {
    let mut import = Import::new(Source::Urls);
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let parsed = if line.len() >= 5 && line[..5].eq_ignore_ascii_case("jdbc:") {
            from_jdbc(line).map(|p| (p.config, p.notes))
        } else {
            ConnectionConfig::from_url(line)
                .map(|c| (c, Vec::new()))
                .map_err(|e| e.to_string())
        };
        match parsed {
            Ok((mut config, notes)) => {
                config.name = match &config.database {
                    Some(db) if config.kind.is_networked() => format!("{}/{db}", config.host),
                    Some(db) => db.clone(),
                    None => config.host.clone(),
                };
                config.remember_password = config.password.is_some();
                import.candidates.push(Candidate { config, notes });
            }
            Err(reason) => import.skipped.push(Skipped {
                name: redact(line),
                reason,
            }),
        }
    }
    import
}

/// The line for the report, without a password that may be in it.
pub(crate) fn redact(line: &str) -> String {
    match (line.find("://"), line.rfind('@')) {
        (Some(start), Some(at)) if at > start => {
            format!("{}://…{}", &line[..start], &line[at..])
        }
        _ => line.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use rowlens_core::DriverKind;

    use super::*;

    #[test]
    fn mixed_urls_comments_and_failures() {
        let import = parse(
            "# my servers\n\
             postgres://ana:pw@db1.example.com:5432/shop?sslmode=require\n\
             \n\
             jdbc:mysql://db2/app\n\
             sqlite:///tmp/x.db\n\
             oracle://ana:topsecret@h/XE\n\
             not a url\n",
        );
        assert_eq!(import.candidates.len(), 3);
        let first = &import.candidates[0].config;
        assert_eq!(first.name, "db1.example.com/shop");
        assert_eq!(first.password.as_deref(), Some("pw"));
        assert!(first.remember_password);
        assert_eq!(import.candidates[1].config.kind, DriverKind::MySql);
        assert_eq!(import.candidates[2].config.kind, DriverKind::Sqlite);
        assert_eq!(import.skipped.len(), 2);
        assert!(
            !import.skipped.iter().any(|s| s.name.contains("topsecret")),
            "a password never reaches the report: {:?}",
            import.skipped.iter().map(|s| &s.name).collect::<Vec<_>>()
        );
    }
}
