//! Editors that keep connections in their `settings.json` (JSON with
//! comments): Azure Data Studio (`datasource.connections`), and VS Code with
//! the SQL Server extension (`mssql.connections`) or SQLTools
//! (`sqltools.connections`). Saved passwords normally live in the editor's
//! credential store; SQLTools can keep one in the file, and it is taken.

use rowlens_core::Product;
use serde_json::Value;

use crate::util::{Fields, candidate, flag, port, product_named, strip_jsonc, text, tunnel};
use crate::{Candidate, Import, Skipped, Source};

const NO_PASSWORD: &str = "The editor keeps saved passwords in its credential store, so the password is not \
     imported: enter it the first time you connect.";

pub fn parse(settings: &str, source: Source) -> Result<Import, String> {
    let value: Value = serde_json::from_str(&strip_jsonc(settings))
        .map_err(|e| format!("settings.json is not valid JSON: {e}"))?;
    let mut import = Import::new(source);
    let mut push = |name: String, result: Result<Candidate, String>| match result {
        Ok(c) => import.candidates.push(c),
        Err(reason) => import.skipped.push(Skipped { name, reason }),
    };
    let list = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    for item in list("datasource.connections") {
        let options = item.get("options").cloned().unwrap_or(Value::Null);
        let name = text(&options, "connectionName")
            .or_else(|| text(&options, "server"))
            .unwrap_or_default();
        let provider = text(&item, "providerName").unwrap_or_default();
        push(name.clone(), azure(&provider, &options, &name));
    }
    for item in list("mssql.connections") {
        let name = text(&item, "profileName")
            .or_else(|| text(&item, "server"))
            .unwrap_or_default();
        push(name.clone(), mssql(&item, &name));
    }
    for item in list("sqltools.connections") {
        let name = text(&item, "name").unwrap_or_default();
        push(name.clone(), sqltools(&item, &name));
    }
    Ok(import)
}

/// `host,port` or `host\instance` as SQL Server tools write a server.
fn sql_server_address(server: &str) -> Result<(String, Option<u16>), String> {
    if server.contains('\\') {
        return Err("it names a SQL Server instance (host\\instance): use its port instead".into());
    }
    Ok(match server.split_once(',') {
        Some((h, p)) => (h.trim().to_owned(), p.trim().parse().ok()),
        None => (server.trim().to_owned(), None),
    })
}

fn integrated(auth: &str) -> Result<(), String> {
    match auth {
        "" | "SqlLogin" | "sqlLogin" => Ok(()),
        "Integrated" => Err("it signs in with Windows authentication".into()),
        other => Err(format!(
            "it signs in with {other}, which is not supported yet"
        )),
    }
}

fn azure(provider: &str, options: &Value, name: &str) -> Result<Candidate, String> {
    let product = match provider.to_ascii_uppercase().as_str() {
        "MSSQL" => Product::SqlServer,
        "PGSQL" => Product::Postgres,
        other => product_named(other).ok_or_else(|| format!("{provider} is not supported yet"))?,
    };
    integrated(&text(options, "authenticationType").unwrap_or_default())?;
    let server = text(options, "server").unwrap_or_default();
    let (host, inline_port) = if product == Product::SqlServer {
        sql_server_address(&server)?
    } else {
        (server, None)
    };
    let fields = Fields {
        name: name.to_owned(),
        host,
        port: inline_port.or_else(|| port(options, "port")),
        user: text(options, "user"),
        password: text(options, "password"),
        database: text(options, "database").or_else(|| text(options, "dbname")),
        ..Fields::default()
    };
    candidate(product, fields, NO_PASSWORD)
}

fn mssql(item: &Value, name: &str) -> Result<Candidate, String> {
    integrated(&text(item, "authenticationType").unwrap_or_default())?;
    let server = text(item, "server").ok_or(if text(item, "connectionString").is_some() {
        "it is a connection string, not a server"
    } else {
        "it has no server"
    })?;
    let (host, inline_port) = sql_server_address(&server)?;
    let fields = Fields {
        name: name.to_owned(),
        host,
        port: inline_port.or_else(|| port(item, "port")),
        user: text(item, "user"),
        password: text(item, "password"),
        database: text(item, "database"),
        ..Fields::default()
    };
    candidate(Product::SqlServer, fields, NO_PASSWORD)
}

fn sqltools(item: &Value, name: &str) -> Result<Candidate, String> {
    let driver = text(item, "driver").unwrap_or_default();
    let product = product_named(&driver).ok_or_else(|| format!("{driver} is not supported yet"))?;
    if text(item, "connectString").is_some() && text(item, "server").is_none() {
        return Err("it is a connection string, not a server".into());
    }
    if text(item, "socketPath").is_some() && text(item, "server").is_none() {
        return Err("it connects through a socket, not a host".into());
    }
    let ssh = (text(item, "ssh").as_deref() == Some("Enabled"))
        .then(|| {
            let o = item.get("sshOptions").cloned().unwrap_or(Value::Null);
            tunnel(
                text(&o, "host"),
                port(&o, "port"),
                text(&o, "username"),
                text(&o, "privateKeyPath"),
                text(&o, "password"),
            )
        })
        .flatten();
    let fields = Fields {
        name: name.to_owned(),
        host: text(item, "server").unwrap_or_default(),
        port: port(item, "port"),
        user: text(item, "username"),
        password: text(item, "password").filter(|_| !flag(item, "askForPassword")),
        database: text(item, "database"),
        file: text(item, "database"),
        ssh,
        ..Fields::default()
    };
    candidate(product, fields, NO_PASSWORD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_all_three_lists_from_settings_with_comments() {
        let settings = r#"{
          // editor settings first
          "editor.fontSize": 14,
          "datasource.connections": [
            {"providerName": "MSSQL", "options": {"connectionName": "Billing", "server": "sql.example.com,1444",
              "database": "billing", "user": "sa", "authenticationType": "SqlLogin"}},
            {"providerName": "MSSQL", "options": {"server": "win", "authenticationType": "Integrated"}},
          ],
          "mssql.connections": [
            {"profileName": "Ops", "server": "ops.example.com", "port": 1433, "user": "ops", "password": ""},
            {"profileName": "Named", "server": "host\\SQLEXPRESS"}
          ],
          "sqltools.connections": [
            {"name": "Shop", "driver": "PostgreSQL", "server": "pg.example.com", "port": 5432,
             "database": "shop", "username": "ana", "password": "plain", "ssh": "Enabled",
             "sshOptions": {"host": "gw", "port": 22, "username": "ana", "privateKeyPath": "/k"}},
            {"name": "Lite", "driver": "SQLite", "database": "/tmp/a.db"},
            {"name": "RS", "driver": "AWS Redshift", "server": "r"}
          ],
        }"#;
        let import = parse(settings, Source::VsCode).unwrap();
        let names: Vec<_> = import
            .candidates
            .iter()
            .map(|c| c.config.name.as_str())
            .collect();
        assert_eq!(names, ["Billing", "Ops", "Shop", "Lite"]);
        let billing = &import.candidates[0].config;
        assert_eq!(
            (billing.host.as_str(), billing.port),
            ("sql.example.com", Some(1444))
        );
        let shop = &import.candidates[2].config;
        assert_eq!(shop.password.as_deref(), Some("plain"));
        assert!(shop.ssh.is_some());
        assert_eq!(
            import.candidates[3].config.database.as_deref(),
            Some("/tmp/a.db")
        );
        assert_eq!(import.skipped.len(), 3, "{:?}", import.skipped);
    }

    #[test]
    fn settings_without_connections_are_empty() {
        let import = parse(r#"{"editor.tabSize": 2}"#, Source::VsCode).unwrap();
        assert!(import.candidates.is_empty() && import.skipped.is_empty());
    }
}
