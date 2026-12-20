//! pgAdmin: *Tools ▸ Import/Export Servers* writes `servers.json`. It never
//! contains passwords.

use rowlens_core::{Product, SshAuth, SshConfig, SslMode};
use serde_json::Value;

use crate::{Candidate, Import, Skipped, Source};

pub fn parse(text: &str) -> Result<Import, String> {
    let root: Value =
        serde_json::from_str(text).map_err(|e| format!("servers.json is not valid JSON: {e}"))?;
    let servers = root
        .get("Servers")
        .and_then(Value::as_object)
        .ok_or("servers.json has no Servers")?;

    let mut import = Import::new(Source::PgAdmin);
    for server in servers.values() {
        let name = text_of(server, "Name").unwrap_or_default();
        let Some(host) = text_of(server, "Host").filter(|h| !h.is_empty()) else {
            import.skipped.push(Skipped {
                name,
                reason: "it connects through a socket or service, not a host".into(),
            });
            continue;
        };
        let mut config = rowlens_core::ConnectionConfig::for_product(Product::Postgres);
        config.name = if name.is_empty() { host.clone() } else { name };
        config.host = host;
        config.port = text_of(server, "Port").and_then(|p| p.parse().ok());
        config.user = text_of(server, "Username").filter(|u| !u.is_empty());
        config.database = text_of(server, "MaintenanceDB").filter(|d| !d.is_empty());
        if let Some(mode) = text_of(server, "SSLMode").and_then(|m| SslMode::parse(&m)) {
            config.ssl_mode = mode;
        }
        config.ssl_root_cert = text_of(server, "SSLRootCert")
            .filter(|p| !p.is_empty())
            .map(Into::into);
        config.group = text_of(server, "Group").filter(|g| !g.is_empty());

        if text_of(server, "UseSSHTunnel").is_some_and(|v| v == "1" || v == "true") {
            let identity = text_of(server, "TunnelAuthentication").is_some_and(|v| v == "1");
            config.ssh = Some(SshConfig {
                host: text_of(server, "TunnelHost").unwrap_or_default(),
                port: text_of(server, "TunnelPort")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(22),
                user: text_of(server, "TunnelUsername").unwrap_or_default(),
                auth: if identity {
                    SshAuth::Key
                } else {
                    SshAuth::Password
                },
                key_path: text_of(server, "TunnelIdentityFile")
                    .filter(|p| identity && !p.is_empty())
                    .map(Into::into),
                ..SshConfig::default()
            });
        }
        import.candidates.push(Candidate {
            config,
            notes: vec![
                "pgAdmin does not export passwords: enter it the first time you connect.".into(),
            ],
        });
    }
    Ok(import)
}

/// Strings and numbers alike (`"Port": 5432` and `"Port": "5432"`), booleans as 0/1.
fn text_of(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "1" } else { "0" }.into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use rowlens_core::SshAuth;

    use super::*;

    #[test]
    fn reads_servers_groups_tls_and_tunnels() {
        let import = parse(
            r#"{"Servers": {
              "1": {"Name": "Reports", "Group": "Servers", "Host": "pg.internal", "Port": 5433,
                    "MaintenanceDB": "postgres", "Username": "ana", "SSLMode": "verify-full",
                    "UseSSHTunnel": 1, "TunnelHost": "gw", "TunnelPort": "2200",
                    "TunnelUsername": "ana", "TunnelAuthentication": 1,
                    "TunnelIdentityFile": "/home/ana/.ssh/id_rsa"},
              "2": {"Name": "Socket", "Host": "", "Username": "x"}
            }}"#,
        )
        .unwrap();
        assert_eq!(import.candidates.len(), 1);
        assert_eq!(import.skipped.len(), 1);
        let c = &import.candidates[0].config;
        assert_eq!(
            (c.name.as_str(), c.host.as_str(), c.port),
            ("Reports", "pg.internal", Some(5433))
        );
        assert_eq!(
            (c.user.as_deref(), c.database.as_deref()),
            (Some("ana"), Some("postgres"))
        );
        assert_eq!(c.ssl_mode, SslMode::VerifyFull);
        assert_eq!(c.group.as_deref(), Some("Servers"));
        let ssh = c.ssh.as_ref().unwrap();
        assert_eq!(
            (ssh.host.as_str(), ssh.port, ssh.auth),
            ("gw", 2200, SshAuth::Key)
        );
        assert!(import.candidates[0].notes[0].contains("password"));
    }

    #[test]
    fn other_json_is_an_error() {
        assert!(parse(r#"{"connections": {}}"#).is_err());
    }
}
