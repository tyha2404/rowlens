//! MySQL Workbench: `connections.xml` (its GRT object format). Each
//! `db.mgmt.Connection` names a driver (TCP, socket or SSH tunnel) and keeps
//! its fields in `parameterValues`. Passwords are in the system keychain
//! (or Workbench's own encrypted vault), never in this file.

use std::collections::HashMap;

use rowlens_core::Product;

use crate::util::{Fields, candidate, tunnel};
use crate::{Import, Skipped, Source};

pub fn parse(xml: &str) -> Result<Import, String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| format!("connections.xml is not valid XML: {e}"))?;
    let mut import = Import::new(Source::Workbench);
    for node in doc.descendants().filter(|n| {
        n.attribute("type") == Some("object")
            && n.attribute("struct-name") == Some("db.mgmt.Connection")
    }) {
        let child = |key: &str| {
            node.children()
                .find(|c| c.is_element() && c.attribute("key") == Some(key))
        };
        let name = child("name")
            .and_then(|n| n.text())
            .unwrap_or_default()
            .to_owned();
        let driver = child("driver")
            .and_then(|n| n.text())
            .unwrap_or_default()
            .trim()
            .to_owned();
        let params: HashMap<&str, String> = child("parameterValues")
            .map(|p| {
                p.children()
                    .filter(|c| c.is_element())
                    .filter_map(|c| {
                        Some((
                            c.attribute("key")?,
                            c.text().unwrap_or("").trim().to_owned(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let param = |k: &str| params.get(k).cloned().filter(|v| !v.is_empty());
        let result = if driver.ends_with("native_socket") {
            Err("it connects through a socket, not a host".to_owned())
        } else if !driver.contains(".native") {
            Err(format!("its driver ({driver}) is not supported yet"))
        } else {
            let ssh = driver
                .ends_with("native_sshtun")
                .then(|| {
                    tunnel(
                        param("sshHost"),
                        None,
                        param("sshUserName"),
                        param("sshKeyFile"),
                        None,
                    )
                })
                .flatten();
            let fields = Fields {
                name: name.clone(),
                host: param("hostName").unwrap_or_default(),
                port: param("port").and_then(|p| p.parse().ok()),
                user: param("userName"),
                password: param("password"),
                database: param("schema"),
                ssh,
                tls: param("useSSL")
                    .and_then(|v| v.parse::<i64>().ok())
                    .map(|v| v >= 2)
                    .filter(|v| *v),
                ..Fields::default()
            };
            candidate(
                Product::MySql,
                fields,
                "MySQL Workbench keeps passwords in the system keychain, so the password is \
                 not imported: enter it the first time you connect.",
            )
        };
        match result {
            Ok(c) => import.candidates.push(c),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
    Ok(import)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tcp_and_tunnelled_connections() {
        let xml = r#"<?xml version="1.0"?>
<data grt_format="2.0">
  <value type="list" content-type="object" content-struct-name="db.mgmt.Connection">
    <value type="object" struct-name="db.mgmt.Connection" id="{1}">
      <link type="object" struct-name="db.mgmt.Driver" key="driver">com.mysql.rdbms.mysql.driver.native</link>
      <value type="string" key="name">Local shop</value>
      <value type="dict" key="parameterValues">
        <value type="string" key="hostName">127.0.0.1</value>
        <value type="int" key="port">3307</value>
        <value type="string" key="userName">root</value>
        <value type="string" key="schema">shop</value>
      </value>
    </value>
    <value type="object" struct-name="db.mgmt.Connection" id="{2}">
      <link type="object" struct-name="db.mgmt.Driver" key="driver">com.mysql.rdbms.mysql.driver.native_sshtun</link>
      <value type="string" key="name">Prod via SSH</value>
      <value type="dict" key="parameterValues">
        <value type="string" key="hostName">10.0.0.5</value>
        <value type="int" key="port">3306</value>
        <value type="string" key="userName">app</value>
        <value type="string" key="sshHost">bastion.example.com:2222</value>
        <value type="string" key="sshUserName">ops</value>
        <value type="string" key="sshKeyFile">/home/ops/.ssh/id_ed25519</value>
      </value>
    </value>
    <value type="object" struct-name="db.mgmt.Connection" id="{3}">
      <link type="object" struct-name="db.mgmt.Driver" key="driver">com.mysql.rdbms.mysql.driver.native_socket</link>
      <value type="string" key="name">Socket</value>
      <value type="dict" key="parameterValues"><value type="string" key="socket">/tmp/mysql.sock</value></value>
    </value>
  </value>
</data>"#;
        let import = parse(xml).unwrap();
        assert_eq!(import.source, Source::Workbench);
        assert_eq!(import.candidates.len(), 2);
        let a = &import.candidates[0].config;
        assert_eq!(
            (a.name.as_str(), a.host.as_str(), a.port),
            ("Local shop", "127.0.0.1", Some(3307))
        );
        assert_eq!(
            (a.user.as_deref(), a.database.as_deref()),
            (Some("root"), Some("shop"))
        );
        let ssh = import.candidates[1].config.ssh.as_ref().unwrap();
        assert_eq!(
            (ssh.host.as_str(), ssh.port, ssh.user.as_str()),
            ("bastion.example.com", 2222, "ops")
        );
        assert_eq!(import.skipped[0].name, "Socket");
    }
}
