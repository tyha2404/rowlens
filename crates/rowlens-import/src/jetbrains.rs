//! DataGrip and the other JetBrains IDEs with the database plugin.
//!
//! A project keeps its data sources in `.idea/`:
//! - `dataSources.xml`: name, driver and JDBC URL of each source;
//! - `dataSources.local.xml`: the user name (this file is not meant to be
//!   shared), keyed by the source's `uuid`;
//! - `sshConfigs.xml`: SSH servers a source can tunnel through.
//!
//! Passwords are not in any of them: the IDE keeps them in the system
//! keychain or a master-key protected store, so they cannot be imported.

use std::collections::HashMap;

use rowlens_core::{SshAuth, SshConfig};

use crate::jdbc::{from_jdbc, refine_product};
use crate::{Candidate, Import, Skipped, Source};

/// The text of the files next to each other in one `.idea` (or config) folder.
pub struct Files<'a> {
    pub data_sources: &'a str,
    pub local: Option<&'a str>,
    pub ssh: Option<&'a str>,
}

pub fn parse(files: &Files) -> Result<Import, String> {
    let sources = roxmltree::Document::parse(files.data_sources)
        .map_err(|e| format!("dataSources.xml is not valid XML: {e}"))?;
    let local = files
        .local
        .map(|text| {
            roxmltree::Document::parse(text).map_err(|e| format!("dataSources.local.xml: {e}"))
        })
        .transpose()?;
    let ssh = files
        .ssh
        .map(|text| roxmltree::Document::parse(text).map_err(|e| format!("sshConfigs.xml: {e}")))
        .transpose()?;

    // Per source, what only the local file knows.
    let mut local_info: HashMap<String, LocalInfo> = HashMap::new();
    if let Some(doc) = &local {
        for node in elements(doc.root(), "data-source") {
            if let Some(uuid) = node.attribute("uuid") {
                local_info.insert(uuid.to_owned(), LocalInfo::read(node));
            }
        }
    }
    let ssh_servers = ssh.as_ref().map(ssh_servers).unwrap_or_default();

    let mut import = Import::new(Source::DataGrip);
    for node in elements(sources.root(), "data-source") {
        let name = node.attribute("name").unwrap_or_default().to_owned();
        let Some(url) = child_text(node, "jdbc-url") else {
            continue; // a folder or a source without a connection
        };
        let uuid = node.attribute("uuid").unwrap_or_default();
        let parsed = match from_jdbc(&url) {
            Ok(parsed) => parsed,
            Err(reason) => {
                import.skipped.push(Skipped { name, reason });
                continue;
            }
        };
        let mut config = parsed.config;
        let mut notes = parsed.notes;
        if let Some(driver) = child_text(node, "driver-ref") {
            refine_product(&mut config, &driver);
        }
        // The same file may hold the user name too (older IDE versions).
        let info = local_info
            .get(uuid)
            .cloned()
            .unwrap_or_else(|| LocalInfo::read(node));
        if config.user.is_none() {
            config.user = info.user.filter(|u| !u.is_empty());
        }
        config.name = if name.is_empty() {
            config.host.clone()
        } else {
            name
        };

        if info.ssh_enabled
            && let Some(ssh_id) = info.ssh_config_id
        {
            match ssh_servers.get(&ssh_id) {
                Some(server) => config.ssh = Some(server.clone()),
                None => notes.push(
                    "It used an SSH tunnel, but its SSH server was not found in sshConfigs.xml."
                        .into(),
                ),
            }
        }
        if config.password.is_none() && config.kind.is_networked() {
            notes.push(
                "DataGrip keeps passwords in the system keychain, so the password is not \
                 imported: enter it the first time you connect."
                    .into(),
            );
        }
        config.remember_password = config.password.is_some();
        import.candidates.push(Candidate { config, notes });
    }
    Ok(import)
}

#[derive(Clone, Default)]
struct LocalInfo {
    user: Option<String>,
    ssh_enabled: bool,
    ssh_config_id: Option<String>,
}

impl LocalInfo {
    fn read(node: roxmltree::Node) -> Self {
        let (ssh_enabled, ssh_config_id) = ssh_properties(node);
        Self {
            user: child_text(node, "user-name"),
            ssh_enabled,
            ssh_config_id,
        }
    }
}

/// `(enabled, ssh config id)` of a data source, from either layout:
/// `<ssh-properties><enabled>true</enabled><ssh-config-id>…</ssh-config-id>`
/// or `<ssh-properties><property name="enabled" value="true"/>…`.
fn ssh_properties(node: roxmltree::Node) -> (bool, Option<String>) {
    let Some(props) = node.children().find(|c| c.has_tag_name("ssh-properties")) else {
        return (false, None);
    };
    let mut enabled = child_text(props, "enabled").is_some_and(|v| v == "true");
    let mut id = child_text(props, "ssh-config-id");
    for property in props.children().filter(|c| c.has_tag_name("property")) {
        let value = property.attribute("value").unwrap_or_default();
        match property.attribute("name") {
            Some("enabled") => enabled = value == "true",
            Some("sshConfigId" | "ssh-config-id") => id = Some(value.to_owned()),
            _ => {}
        }
    }
    (enabled, id)
}

/// `<sshConfig id host port username authType keyPath>` elements by id.
fn ssh_servers(doc: &roxmltree::Document) -> HashMap<String, SshConfig> {
    elements(doc.root(), "sshConfig")
        .filter_map(|node| {
            let id = node.attribute("id")?;
            let auth = match node.attribute("authType") {
                Some("PASSWORD") => SshAuth::Password,
                Some("KEY_PAIR") => SshAuth::Key,
                _ => SshAuth::Agent, // OPEN_SSH: ~/.ssh/config and the agent
            };
            Some((
                id.to_owned(),
                SshConfig {
                    host: node.attribute("host")?.to_owned(),
                    port: node
                        .attribute("port")
                        .and_then(|p| p.parse().ok())
                        .unwrap_or(22),
                    user: node.attribute("username").unwrap_or_default().to_owned(),
                    auth,
                    key_path: node
                        .attribute("keyPath")
                        .filter(|p| !p.is_empty() && auth == SshAuth::Key)
                        .map(Into::into),
                    ..SshConfig::default()
                },
            ))
        })
        .collect()
}

fn elements<'a, 'input>(
    root: roxmltree::Node<'a, 'input>,
    tag: &'static str,
) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    root.descendants().filter(move |n| n.has_tag_name(tag))
}

fn child_text(node: roxmltree::Node, tag: &str) -> Option<String> {
    node.children()
        .find(|c| c.has_tag_name(tag))
        .and_then(|c| c.text())
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use rowlens_core::{DriverKind, SshAuth};

    use super::*;

    const SOURCES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="DataSourceManagerImpl" format="xml" multifile-model="true">
    <data-source source="LOCAL" name="@localhost" uuid="aaa">
      <driver-ref>postgresql</driver-ref>
      <synchronize>true</synchronize>
      <jdbc-driver>org.postgresql.Driver</jdbc-driver>
      <jdbc-url>jdbc:postgresql://localhost:5432/postgres</jdbc-url>
      <working-dir>$ProjectFileDir$</working-dir>
    </data-source>
    <data-source source="LOCAL" name="prod mysql" uuid="bbb">
      <driver-ref>mysql.8</driver-ref>
      <jdbc-url>jdbc:mysql://mysql.internal:3306/app?useSSL=true</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="legacy" uuid="ccc">
      <driver-ref>oracle</driver-ref>
      <jdbc-url>jdbc:oracle:thin:@//h:1521/XE</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="a folder" uuid="ddd"></data-source>
  </component>
</project>"#;

    const LOCAL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="dataSourceStorageLocal" created-in="PY-241.1">
    <data-source name="@localhost" uuid="aaa">
      <database-info product="PostgreSQL" version="16.1" jdbc-version="4.2" driver-name="PostgreSQL JDBC Driver" driver-version="42.7" dbms="POSTGRES" exact-version="16.1" exact-driver-version="42.7">
        <identifier-quote-string>&quot;</identifier-quote-string>
      </database-info>
      <secret-storage>master_key</secret-storage>
      <user-name>postgres</user-name>
    </data-source>
    <data-source name="prod mysql" uuid="bbb">
      <secret-storage>master_key</secret-storage>
      <user-name>app</user-name>
      <ssh-properties>
        <enabled>true</enabled>
        <ssh-config-id>ssh-1</ssh-config-id>
      </ssh-properties>
    </data-source>
  </component>
</project>"#;

    const SSH: &str = r#"<project version="4"><component name="SshConfigs">
  <sshConfig authType="KEY_PAIR" host="bastion.example.com" id="ssh-1" port="2222" username="deploy" keyPath="/home/me/.ssh/id_ed25519" />
</component></project>"#;

    #[test]
    fn reads_urls_users_and_tunnels_from_the_three_files() {
        let import = parse(&Files {
            data_sources: SOURCES,
            local: Some(LOCAL),
            ssh: Some(SSH),
        })
        .unwrap();
        assert_eq!(import.candidates.len(), 2);
        let pg = &import.candidates[0];
        assert_eq!(pg.config.name, "@localhost");
        assert_eq!(pg.config.kind, DriverKind::Postgres);
        assert_eq!(pg.config.user.as_deref(), Some("postgres"));
        assert_eq!(pg.config.database.as_deref(), Some("postgres"));
        assert!(!pg.config.remember_password);
        assert!(pg.notes[0].contains("keychain"), "{:?}", pg.notes);

        let my = &import.candidates[1];
        assert_eq!(my.config.user.as_deref(), Some("app"));
        let ssh = my.config.ssh.as_ref().expect("tunnel");
        assert_eq!(
            (ssh.host.as_str(), ssh.port, ssh.user.as_str(), ssh.auth),
            ("bastion.example.com", 2222, "deploy", SshAuth::Key)
        );
        assert_eq!(
            ssh.key_path.as_deref(),
            Some(std::path::Path::new("/home/me/.ssh/id_ed25519"))
        );
    }

    #[test]
    fn unsupported_sources_are_reported_not_dropped_silently() {
        let import = parse(&Files {
            data_sources: SOURCES,
            local: None,
            ssh: None,
        })
        .unwrap();
        assert_eq!(import.skipped.len(), 1);
        assert_eq!(import.skipped[0].name, "legacy");
        assert!(import.skipped[0].reason.contains("Oracle"));
        // Without the local file there is no user, but the sources still import.
        assert_eq!(import.candidates.len(), 2);
        assert_eq!(import.candidates[0].config.user, None);
    }

    #[test]
    fn property_style_ssh_settings_are_understood_too() {
        let local = r#"<project><component name="x">
          <data-source name="n" uuid="bbb"><user-name>u</user-name>
            <ssh-properties><property name="enabled" value="true"/><property name="sshConfigId" value="ssh-1"/></ssh-properties>
          </data-source></component></project>"#;
        let import = parse(&Files {
            data_sources: SOURCES,
            local: Some(local),
            ssh: Some(SSH),
        })
        .unwrap();
        assert!(import.candidates[1].config.ssh.is_some());
    }

    #[test]
    fn the_driver_name_picks_cockroachdb_or_tidb() {
        let sources = r#"<project><component>
          <data-source name="crdb" uuid="1"><driver-ref>cockroachdb</driver-ref>
            <jdbc-url>jdbc:postgresql://crdb.internal:26257/defaultdb</jdbc-url></data-source>
          <data-source name="tidb" uuid="2"><driver-ref>tidb</driver-ref>
            <jdbc-url>jdbc:mysql://tidb.internal:4000/test</jdbc-url></data-source>
        </component></project>"#;
        let files = Files {
            data_sources: sources,
            local: None,
            ssh: None,
        };
        let import = parse(&files).unwrap();
        assert_eq!(
            import.candidates[0].config.product(),
            rowlens_core::Product::CockroachDb
        );
        assert_eq!(
            import.candidates[1].config.product(),
            rowlens_core::Product::TiDb
        );
    }

    #[test]
    fn invalid_xml_is_an_error() {
        let files = Files {
            data_sources: "<project",
            local: None,
            ssh: None,
        };
        assert!(parse(&files).is_err());
    }
}
