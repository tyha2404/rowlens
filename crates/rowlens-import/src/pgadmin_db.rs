//! pgAdmin's own database (`~/.pgadmin/pgadmin4.db`, SQLite): the servers
//! saved in the app. Opened read-only. Saved passwords are encrypted with a
//! key pgAdmin keeps to itself, so they are not imported.

use std::path::Path;

use rowlens_core::{ConnectionConfig, Product, SshAuth, SshConfig, SslMode};
use rusqlite::{Connection, OpenFlags};

use crate::{Candidate, Import, Skipped, Source};

pub fn read(path: &Path) -> Result<Import, String> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("cannot open pgAdmin's database: {e}"))?;

    // Versions of pgAdmin differ in their columns: ask for what exists.
    let columns: Vec<String> = db
        .prepare("PRAGMA table_info(server)")
        .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(1))?.collect())
        .map_err(|e| format!("this is not a pgAdmin database: {e}"))?;
    if columns.is_empty() {
        return Err("this is not a pgAdmin database (no server table)".into());
    }
    let col = |name: &str| {
        if columns.iter().any(|c| c == name) {
            format!("s.{name}")
        } else {
            "NULL".to_owned()
        }
    };
    let has_groups = db.prepare("SELECT 1 FROM servergroup LIMIT 1").is_ok();
    let group = if has_groups && columns.iter().any(|c| c == "servergroup_id") {
        "g.name"
    } else {
        "NULL"
    };
    let join = if group == "NULL" {
        ""
    } else {
        "LEFT JOIN servergroup g ON g.id = s.servergroup_id"
    };
    // pgAdmin's throw-away "ad hoc" servers are not saved connections.
    let saved_only = if columns.iter().any(|c| c == "is_adhoc") {
        "WHERE COALESCE(s.is_adhoc, 0) = 0"
    } else {
        ""
    };
    let sql = format!(
        "SELECT {name}, {host}, {port}, {db}, {user}, {ssh}, {th}, {tp}, {tu}, {ta}, {ti}, \
         {params}, {group} FROM server s {join} {saved_only} ORDER BY 13, 1",
        name = col("name"),
        host = col("host"),
        port = col("port"),
        db = col("maintenance_db"),
        user = col("username"),
        ssh = col("use_ssh_tunnel"),
        th = col("tunnel_host"),
        tp = col("tunnel_port"),
        tu = col("tunnel_username"),
        ta = col("tunnel_authentication"),
        ti = col("tunnel_identity_file"),
        params = col("connection_params"),
    );
    let mut statement = db
        .prepare(&sql)
        .map_err(|e| format!("cannot read pgAdmin's servers: {e}"))?;
    let rows = statement
        .query_map([], |r| {
            Ok(Row {
                name: text(r, 0),
                host: text(r, 1),
                port: int(r, 2),
                database: text(r, 3),
                user: text(r, 4),
                ssh: int(r, 5),
                tunnel_host: text(r, 6),
                tunnel_port: int(r, 7),
                tunnel_user: text(r, 8),
                tunnel_auth: int(r, 9),
                tunnel_key: text(r, 10),
                params: text(r, 11),
                group: text(r, 12),
            })
        })
        .map_err(|e| format!("cannot read pgAdmin's servers: {e}"))?;

    let mut import = Import::new(Source::PgAdmin);
    for row in rows {
        let row = row.map_err(|e| format!("cannot read pgAdmin's servers: {e}"))?;
        let name = row.name.clone().unwrap_or_default();
        match row.into_candidate() {
            Ok(candidate) => import.candidates.push(candidate),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
    Ok(import)
}

/// pgAdmin's versions (and hand edits) store the same column as a number or as
/// text: read either, and treat anything else as missing.
fn int(row: &rusqlite::Row<'_>, ix: usize) -> Option<i64> {
    use rusqlite::types::ValueRef;
    match row.get_ref(ix).ok()? {
        ValueRef::Integer(i) => Some(i),
        ValueRef::Text(t) => std::str::from_utf8(t).ok()?.trim().parse().ok(),
        _ => None,
    }
}

fn text(row: &rusqlite::Row<'_>, ix: usize) -> Option<String> {
    use rusqlite::types::ValueRef;
    match row.get_ref(ix).ok()? {
        ValueRef::Text(t) => std::str::from_utf8(t).ok().map(str::to_owned),
        ValueRef::Integer(i) => Some(i.to_string()),
        _ => None,
    }
}

struct Row {
    name: Option<String>,
    host: Option<String>,
    port: Option<i64>,
    database: Option<String>,
    user: Option<String>,
    ssh: Option<i64>,
    tunnel_host: Option<String>,
    tunnel_port: Option<i64>,
    tunnel_user: Option<String>,
    tunnel_auth: Option<i64>,
    tunnel_key: Option<String>,
    params: Option<String>,
    group: Option<String>,
}

impl Row {
    fn into_candidate(self) -> Result<Candidate, String> {
        let host = self
            .host
            .filter(|h| !h.is_empty())
            .ok_or("it connects through a service or a socket, not a host")?;
        let mut config = ConnectionConfig::for_product(Product::Postgres);
        config.name = self
            .name
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| host.clone());
        config.host = host;
        config.port = self.port.and_then(|p| u16::try_from(p).ok());
        config.database = self.database.filter(|d| !d.is_empty());
        config.user = self.user.filter(|u| !u.is_empty());
        config.group = self.group.filter(|g| !g.is_empty());
        if let Some(params) = self
            .params
            .and_then(|p| serde_json::from_str::<serde_json::Value>(&p).ok())
        {
            if let Some(mode) = params
                .get("sslmode")
                .and_then(|m| m.as_str())
                .and_then(SslMode::parse)
            {
                config.ssl_mode = mode;
            }
            config.ssl_root_cert = params
                .get("sslrootcert")
                .and_then(|p| p.as_str())
                .filter(|p| !p.is_empty())
                .map(Into::into);
        }
        if self.ssh.is_some_and(|v| v != 0) {
            let key = self.tunnel_auth.is_some_and(|v| v != 0);
            config.ssh = Some(SshConfig {
                host: self.tunnel_host.unwrap_or_default(),
                port: self
                    .tunnel_port
                    .and_then(|p| u16::try_from(p).ok())
                    .unwrap_or(22),
                user: self.tunnel_user.unwrap_or_default(),
                auth: if key { SshAuth::Key } else { SshAuth::Password },
                key_path: self
                    .tunnel_key
                    .filter(|p| key && !p.is_empty())
                    .map(Into::into),
                ..SshConfig::default()
            });
        }
        crate::jdbc::refine_product(&mut config, "");
        Ok(Candidate {
            config,
            notes: vec![
                "pgAdmin encrypts the passwords it saves, so the password is not imported: \
                 enter it the first time you connect."
                    .into(),
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use rowlens_core::SshAuth;

    use super::*;

    #[test]
    fn reads_servers_groups_tls_and_tunnels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pgadmin4.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE servergroup (id INTEGER PRIMARY KEY, user_id INTEGER, name TEXT);
             CREATE TABLE server (id INTEGER PRIMARY KEY, user_id INTEGER, servergroup_id INTEGER,
               name TEXT, host TEXT, port INTEGER, maintenance_db TEXT, username TEXT,
               service TEXT, use_ssh_tunnel INTEGER, tunnel_host TEXT, tunnel_port INTEGER,
               tunnel_username TEXT, tunnel_authentication INTEGER, tunnel_identity_file TEXT,
               connection_params TEXT, password TEXT, is_adhoc INTEGER);
             INSERT INTO servergroup VALUES (1, 1, 'Servers');
             INSERT INTO server VALUES (1, 1, 1, 'Reports', 'pg.internal', 5433, 'postgres', 'ana',
               NULL, 1, 'gw', 2200, 'ana', 1, '/home/ana/.ssh/id', '{\"sslmode\":\"verify-full\"}', 'ENCRYPTED', 0);
             INSERT INTO server VALUES (3, 1, 1, 'Scratch', 'tmp', 5432, 'postgres', 'u',
               NULL, 0, NULL, NULL, NULL, 0, NULL, NULL, NULL, 1);
             INSERT INTO server VALUES (2, 1, 1, 'Socket', '', 5432, 'postgres', 'x',
               'svc', 0, NULL, NULL, NULL, 0, NULL, NULL, NULL, NULL);",
        )
        .unwrap();
        drop(db);

        let import = read(&path).unwrap();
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
        assert_eq!(
            (c.ssl_mode, c.group.as_deref()),
            (SslMode::VerifyFull, Some("Servers"))
        );
        assert!(c.password.is_none(), "encrypted passwords are never read");
        let ssh = c.ssh.as_ref().unwrap();
        assert_eq!(
            (ssh.host.as_str(), ssh.port, ssh.auth),
            ("gw", 2200, SshAuth::Key)
        );
    }

    #[test]
    fn ports_stored_as_text_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pgadmin4.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE server (id INTEGER PRIMARY KEY, name TEXT, host TEXT, port TEXT,
               maintenance_db TEXT, username TEXT, use_ssh_tunnel TEXT, tunnel_host TEXT,
               tunnel_port TEXT, tunnel_authentication TEXT);
             INSERT INTO server VALUES (1, 'T', 'h', '6543', 'postgres', 'u', '1', 'gw', '2222', '0');",
        )
        .unwrap();
        drop(db);
        let import = read(&path).unwrap();
        let c = &import.candidates[0].config;
        assert_eq!(c.port, Some(6543));
        assert_eq!(c.ssh.as_ref().unwrap().port, 2222);
    }

    #[test]
    fn older_databases_without_newer_columns_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pgadmin4.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE server (id INTEGER PRIMARY KEY, name TEXT, host TEXT, port INTEGER,
               maintenance_db TEXT, username TEXT);
             INSERT INTO server VALUES (1, 'Old', 'h', 5432, 'postgres', 'u');",
        )
        .unwrap();
        drop(db);
        assert_eq!(read(&path).unwrap().candidates.len(), 1);

        let other = dir.path().join("other.db");
        Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE t (x)")
            .unwrap();
        assert!(read(&other).is_err());
    }
}
