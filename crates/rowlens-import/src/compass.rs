//! MongoDB Compass: one JSON file per connection in its `Connections` folder.
//! The connection string is there; the password is encrypted in the same
//! file with a key Compass keeps in the system keychain, so it is not imported.

use rowlens_core::{ConnectionConfig, Product, SslMode};
use serde_json::Value;

use crate::jdbc::decode;
use crate::urls::redact;
use crate::{Candidate, Import, Skipped, Source};

pub fn parse(text: &str) -> Result<Import, String> {
    let root: Value = serde_json::from_str(text)
        .map_err(|e| format!("a Compass connection file is not valid JSON: {e}"))?;
    let info = root
        .get("connectionInfo")
        .ok_or("this is not a MongoDB Compass connection file")?;
    let string = info
        .get("connectionOptions")
        .and_then(|o| o.get("connectionString"))
        .and_then(Value::as_str)
        .ok_or("the connection has no connection string")?;
    let favorite = info
        .get("favorite")
        .and_then(|f| f.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let mut import = Import::new(Source::Compass);
    match from_string(string, favorite) {
        Ok(candidate) => import.candidates.push(candidate),
        Err(reason) => import.skipped.push(Skipped {
            name: redact(string),
            reason,
        }),
    }
    Ok(import)
}

/// `mongodb://[user[:password]@]host1[:port],host2…/[db][?options]`.
fn from_string(string: &str, name: Option<String>) -> Result<Candidate, String> {
    let string = string.trim();
    if string.starts_with("mongodb+srv://") {
        return Err(
            "a mongodb+srv:// (Atlas) address is not supported yet: use the host list".into(),
        );
    }
    let rest = string
        .strip_prefix("mongodb://")
        .ok_or("it is not a mongodb:// connection string")?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (userinfo, hosts) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    let mut hosts = hosts.split(',').filter(|h| !h.is_empty());
    let first = hosts.next().ok_or("it has no host")?;
    let (host, port) = crate::jdbc::split_host_port(first)
        .ok_or_else(|| format!("`{first}` is not a valid host and port"))?;

    let mut config = ConnectionConfig::for_product(Product::MongoDb);
    let mut notes = Vec::new();
    config.host = host;
    config.port = port;
    if hosts.next().is_some() {
        notes.push(format!(
            "The connection lists several hosts; only the first ({first}) was imported."
        ));
    }
    if let Some(userinfo) = userinfo {
        let (user, password) = match userinfo.split_once(':') {
            Some((u, p)) => (u, Some(p)),
            None => (userinfo, None),
        };
        config.user = Some(decode(user)).filter(|u| !u.is_empty());
        config.password = password.map(decode).filter(|p| !p.is_empty());
    }
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    config.database = Some(decode(path.trim_start_matches('/'))).filter(|d| !d.is_empty());
    for pair in query.split('&') {
        if let Some((key, value)) = pair.split_once('=')
            && matches!(key.to_ascii_lowercase().as_str(), "tls" | "ssl")
            && value.eq_ignore_ascii_case("true")
        {
            config.ssl_mode = SslMode::Require;
        }
    }
    config.name = name.unwrap_or_else(|| match &config.database {
        Some(db) => format!("{}/{db}", config.host),
        None => config.host.clone(),
    });
    if config.password.is_none() && config.user.is_some() {
        notes.push(
            "Compass keeps the password encrypted in its own store, so it is not imported: \
             enter it the first time you connect."
                .into(),
        );
    }
    config.remember_password = config.password.is_some();
    Ok(Candidate { config, notes })
}

#[cfg(test)]
mod tests {
    use rowlens_core::{DriverKind, SslMode};

    use super::*;

    fn file(string: &str, favorite: Option<&str>) -> String {
        let mut info = serde_json::json!({
            "id": "x",
            "connectionOptions": {"connectionString": string}
        });
        if let Some(name) = favorite {
            info["favorite"] = serde_json::json!({"name": name});
        }
        serde_json::json!({"_id": "x", "connectionInfo": info, "connectionSecrets": "abc", "version": 1})
            .to_string()
    }

    #[test]
    fn reads_host_user_database_tls_and_favorite_name() {
        let import = parse(&file(
            "mongodb://ana@m1.example.com:27018,m2.example.com/logs?tls=true",
            Some("Logs"),
        ))
        .unwrap();
        let c = &import.candidates[0];
        let k = &c.config;
        assert_eq!(
            (k.kind, k.name.as_str(), k.port),
            (DriverKind::MongoDb, "Logs", Some(27018))
        );
        assert_eq!(
            (k.user.as_deref(), k.database.as_deref()),
            (Some("ana"), Some("logs"))
        );
        assert_eq!(
            (k.host.as_str(), k.ssl_mode),
            ("m1.example.com", SslMode::Require)
        );
        assert!(c.notes.iter().any(|n| n.contains("several hosts")));
        assert!(c.notes.iter().any(|n| n.contains("password")));
    }

    #[test]
    fn a_plain_local_connection_and_unsupported_ones() {
        let local = parse(&file(
            "mongodb://localhost:27017/?directConnection=true",
            None,
        ))
        .unwrap();
        let k = &local.candidates[0];
        assert_eq!(k.config.name, "localhost");
        assert!(k.notes.is_empty(), "no user, no password to ask for");

        let srv = parse(&file(
            "mongodb+srv://u:secret@cluster0.abc.mongodb.net/db",
            None,
        ))
        .unwrap();
        assert!(srv.candidates.is_empty());
        assert!(srv.skipped[0].reason.contains("srv"));
        assert!(
            !srv.skipped[0].name.contains("secret"),
            "no password in the report"
        );
        assert!(parse("{}").is_err());
    }
}
