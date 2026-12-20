//! JDBC URLs (what DataGrip and DBeaver store) to Rowlens connections.
//!
//! Only what Rowlens understands is kept: host, port, database, user and the
//! TLS mode. Driver-specific properties (`currentSchema`, `useUnicode`…) are
//! dropped rather than passed on, because Rowlens hands unknown options to
//! the server as session settings.

use rowlens_core::{ConnectionConfig, DriverKind, Product, SslMode};

/// A connection read from a JDBC URL, with remarks for the person importing.
#[derive(Debug)]
pub struct FromJdbc {
    pub config: ConnectionConfig,
    pub notes: Vec<String>,
}

/// Parse `jdbc:postgresql://host:5432/db?ssl=true` and friends.
pub fn from_jdbc(url: &str) -> Result<FromJdbc, String> {
    let mut parsed = parse_jdbc(url)?;
    refine_product(&mut parsed.config, "");
    Ok(parsed)
}

/// CockroachDB, YugabyteDB, Neon, TiDB… speak the PostgreSQL or MySQL
/// protocol, so their JDBC URLs say `postgresql` or `mysql`. The other tool
/// still knows which one it is (its driver name: `hint`), and a few have
/// telling host names. Pick the matching Rowlens product, with its default
/// port and TLS policy where the URL did not say.
pub(crate) fn refine_product(config: &mut ConnectionConfig, hint: &str) {
    let hint = hint.to_ascii_lowercase();
    let host = config.host.to_ascii_lowercase();
    let product = match config.kind {
        DriverKind::Postgres => {
            if hint.contains("cockroach") {
                Product::CockroachDb
            } else if hint.contains("yugabyte") {
                Product::YugabyteDb
            } else if hint.contains("timescale") {
                Product::TimescaleDb
            } else if hint.contains("supabase") || host.contains("supabase.") {
                Product::Supabase
            } else if hint.contains("neon") || host.ends_with(".neon.tech") {
                Product::Neon
            } else {
                return;
            }
        }
        DriverKind::MySql => {
            if hint.contains("tidb") {
                Product::TiDb
            } else if hint.contains("planetscale") || host.ends_with(".psdb.cloud") {
                Product::PlanetScale
            } else {
                return;
            }
        }
        _ => return,
    };
    let before = config.product();
    config.product = Some(product);
    if config.port.is_none() {
        config.port = product
            .default_port()
            .filter(|p| Some(*p) != before.default_port());
    }
    if config.ssl_mode == before.default_ssl_mode() {
        config.ssl_mode = product.default_ssl_mode();
    }
}

fn parse_jdbc(url: &str) -> Result<FromJdbc, String> {
    let url = url.trim();
    let rest = strip_prefix_ci(url, "jdbc:").unwrap_or(url);
    let (subprotocol, rest) = rest
        .split_once(':')
        .ok_or_else(|| format!("`{url}` is not a JDBC URL"))?;
    let sub = subprotocol.to_ascii_lowercase();
    match sub.as_str() {
        "postgresql" | "postgres" => network(Product::Postgres, rest, Dialect::Postgres),
        "mysql" | "mariadb" => network(Product::MySql, rest, Dialect::MySql),
        "mongodb" => network(Product::MongoDb, rest, Dialect::Plain),
        // Rowlens connects to listed hosts only: an Atlas address would
        // import as a host that does not exist.
        "mongodb+srv" => Err("a mongodb+srv:// (Atlas) address is not supported yet".into()),
        "redis" | "rediss" => network(Product::Redis, rest, Dialect::Plain),
        "sqlserver" | "microsoft:sqlserver" => sql_server(rest),
        "jtds" => match rest.split_once(':') {
            Some((inner, rest)) if inner.eq_ignore_ascii_case("sqlserver") => sql_server(rest),
            _ => Err("this jTDS driver is not supported".into()),
        },
        "sqlite" => sqlite(rest),
        other => Err(format!("{} is not supported yet", display(other))),
    }
}

#[derive(Clone, Copy)]
enum Dialect {
    Postgres,
    MySql,
    Plain,
}

fn display(subprotocol: &str) -> String {
    match subprotocol {
        "oracle" => "Oracle".into(),
        "h2" => "H2".into(),
        "clickhouse" | "ch" => "ClickHouse".into(),
        "db2" => "Db2".into(),
        "snowflake" => "Snowflake".into(),
        "duckdb" => "DuckDB".into(),
        "cassandra" => "Cassandra".into(),
        "derby" => "Derby".into(),
        "hsqldb" => "HSQLDB".into(),
        "firebirdsql" => "Firebird".into(),
        "informix-sqli" => "Informix".into(),
        other => format!("the `{other}` driver"),
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

fn network(product: Product, rest: &str, dialect: Dialect) -> Result<FromJdbc, String> {
    let mut config = ConnectionConfig::for_product(product);
    let mut notes = Vec::new();

    // `//[user[:password]@]host[:port][,host2…][/database][?params]`, or the
    // short `database` form of the PostgreSQL driver (host: localhost).
    let (authority, path_and_query) = match rest.strip_prefix("//") {
        Some(after) => {
            let end = after.find(['/', '?', ';']).unwrap_or(after.len());
            (&after[..end], &after[end..])
        }
        None => ("", rest),
    };
    let (userinfo, hosts) = match authority.rsplit_once('@') {
        Some((userinfo, hosts)) => (Some(userinfo), hosts),
        None => (None, authority),
    };
    let mut hosts = hosts.split(',').filter(|h| !h.is_empty());
    if let Some(first) = hosts.next() {
        let (host, port) = split_host_port(first)
            .ok_or_else(|| format!("`{first}` is not a valid host and port"))?;
        config.host = host;
        config.port = port;
        if hosts.next().is_some() {
            notes.push(format!(
                "The URL lists several hosts; only the first ({first}) was imported."
            ));
        }
    } else if rest.starts_with("//") {
        return Err("the URL has no host".into());
    }
    if let Some(userinfo) = userinfo {
        let (user, password) = match userinfo.split_once(':') {
            Some((u, p)) => (u, Some(p)),
            None => (userinfo, None),
        };
        config.user = non_empty(decode(user));
        config.password = password.map(decode).filter(|p| !p.is_empty());
    }

    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path_and_query, ""),
    };
    let database = path.trim_start_matches('/');
    let database = database.split(';').next().unwrap_or("");
    config.database = non_empty(decode(database));

    for (key, value) in params(query) {
        apply_param(&mut config, dialect, &key, &value);
    }
    Ok(FromJdbc { config, notes })
}

fn apply_param(config: &mut ConnectionConfig, dialect: Dialect, key: &str, value: &str) {
    match (dialect, key.to_ascii_lowercase().as_str()) {
        (_, "user" | "username") => config.user = non_empty(value.to_owned()),
        (_, "password") => config.password = non_empty(value.to_owned()),
        (Dialect::Postgres, "ssl") => {
            config.ssl_mode = if is_true(value) {
                SslMode::Require
            } else {
                SslMode::Disable
            }
        }
        (Dialect::Postgres, "sslmode") => {
            if let Some(mode) = SslMode::parse(value) {
                config.ssl_mode = mode;
            }
        }
        (Dialect::Postgres, "sslrootcert") => config.ssl_root_cert = Some(value.into()),
        (Dialect::MySql, "usessl" | "requiressl") => {
            config.ssl_mode = if is_true(value) {
                SslMode::Require
            } else {
                SslMode::Disable
            }
        }
        (Dialect::MySql, "sslmode") => {
            if let Some(mode) = SslMode::parse(value) {
                config.ssl_mode = mode;
            }
        }
        (Dialect::Plain, "tls" | "ssl") if is_true(value) => config.ssl_mode = SslMode::Require,
        _ => {}
    }
}

fn sql_server(rest: &str) -> Result<FromJdbc, String> {
    let mut config = ConnectionConfig::for_product(Product::SqlServer);
    let mut notes = Vec::new();
    let after = rest.strip_prefix("//").unwrap_or(rest);
    let end = after.find([';', '/', '?']).unwrap_or(after.len());
    let (server, props) = (&after[..end], &after[end..]);
    let (server, instance) = match server.split_once('\\') {
        Some((host, instance)) => (host, Some(instance)),
        None => (server, None),
    };
    if !server.is_empty() {
        let (host, port) =
            split_host_port(server).ok_or_else(|| format!("`{server}` is not host[:port]"))?;
        config.host = host;
        config.port = port;
    }
    if let Some(instance) = instance {
        notes.push(format!(
            "The named instance `{instance}` was dropped: enter the port it listens on."
        ));
    }
    let (mut encrypt, mut trust) = (None, false);
    for prop in props.trim_start_matches(['/', ';', '?']).split(';') {
        let Some((key, value)) = prop.split_once('=') else {
            continue;
        };
        let value = value.trim_matches(['{', '}']);
        match key.trim().to_ascii_lowercase().as_str() {
            "databasename" | "database" => config.database = non_empty(value.to_owned()),
            "user" | "username" | "userid" => config.user = non_empty(value.to_owned()),
            "password" => config.password = non_empty(value.to_owned()),
            "instancename" => notes.push(format!(
                "The named instance `{value}` was dropped: enter the port it listens on."
            )),
            "encrypt" => encrypt = Some(value.to_ascii_lowercase()),
            "trustservercertificate" => trust = is_true(value),
            "integratedsecurity" if is_true(value) => notes.push(
                "Windows authentication is not supported yet: enter a SQL Server login.".into(),
            ),
            _ => {}
        }
    }
    match encrypt.as_deref() {
        Some("false" | "no" | "disabled" | "optional") => config.ssl_mode = SslMode::Disable,
        Some(_) => {
            config.ssl_mode = if trust {
                SslMode::Require
            } else {
                SslMode::VerifyFull
            }
        }
        None => {}
    }
    Ok(FromJdbc { config, notes })
}

fn sqlite(rest: &str) -> Result<FromJdbc, String> {
    let path = rest.strip_prefix("file:").unwrap_or(rest);
    let path = path.split('?').next().unwrap_or("");
    if path.is_empty() || path.starts_with(':') {
        return Err("an in-memory SQLite database has nothing to import".into());
    }
    let mut config = ConnectionConfig::for_product(Product::Sqlite);
    config.database = Some(path.to_owned());
    Ok(FromJdbc {
        config,
        notes: Vec::new(),
    })
}

/// `host`, `host:port`, `[::1]` or `[::1]:5432`.
pub(crate) fn split_host_port(text: &str) -> Option<(String, Option<u16>)> {
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => Some(p.parse().ok()?),
            None if after.is_empty() => None,
            None => return None,
        };
        return (!host.is_empty()).then(|| (host.to_owned(), port));
    }
    match text.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => {
            (!host.is_empty()).then(|| Some((host.to_owned(), Some(port.parse().ok()?))))?
        }
        Some(_) => None,
        None => (!text.is_empty()).then(|| (text.to_owned(), None)),
    }
}

fn params(query: &str) -> impl Iterator<Item = (String, String)> + '_ {
    query
        .split(['&', ';'])
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
}

fn is_true(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "required" | "require"
    )
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// Percent-decoding (`%40` → `@`); `+` stays a plus, as in a JDBC URL.
pub(crate) fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // `get`, not a slice: a multi-byte character after `%` is not a boundary.
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use rowlens_core::DriverKind;

    use super::*;

    fn parse(url: &str) -> FromJdbc {
        from_jdbc(url).unwrap_or_else(|e| panic!("{url}: {e}"))
    }

    #[test]
    fn percent_decoding_never_splits_a_character() {
        assert_eq!(decode("a%40b"), "a@b");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%4"), "%zz%4");
        // A multi-byte character right after `%` used to panic the slice.
        assert_eq!(decode("p%aé"), "p%aé");
        assert_eq!(decode("%é"), "%é");
        let srv = from_jdbc("jdbc:mongodb+srv://c0.example.net/db").unwrap_err();
        assert!(srv.contains("srv"), "{srv}");
    }

    #[test]
    fn postgres_with_port_database_and_tls() {
        let c = parse("jdbc:postgresql://db.example.com:6432/shop?ssl=true&sslmode=verify-full&currentSchema=app").config;
        assert_eq!(c.kind, DriverKind::Postgres);
        assert_eq!((c.host.as_str(), c.port), ("db.example.com", Some(6432)));
        assert_eq!(c.database.as_deref(), Some("shop"));
        assert_eq!(c.ssl_mode, SslMode::VerifyFull);
        assert!(c.options.is_empty(), "unknown properties are not passed on");
    }

    #[test]
    fn postgres_short_form_and_multiple_hosts() {
        let c = parse("jdbc:postgresql:orders").config;
        assert_eq!(
            (c.host.as_str(), c.database.as_deref()),
            ("localhost", Some("orders"))
        );
        let many = parse("jdbc:postgresql://a:5432,b:5433/db");
        assert_eq!(many.config.host, "a");
        assert!(many.notes[0].contains("several hosts"));
    }

    #[test]
    fn user_and_password_in_the_url_are_read() {
        let c = parse("jdbc:postgresql://me:p%40ss@h/db").config;
        assert_eq!(c.user.as_deref(), Some("me"));
        assert_eq!(c.password.as_deref(), Some("p@ss"));
        let c = parse("jdbc:mysql://h/db?user=bob&password=x%20y").config;
        assert_eq!(c.user.as_deref(), Some("bob"));
        assert_eq!(c.password.as_deref(), Some("x y"));
    }

    #[test]
    fn mysql_and_mariadb() {
        let c = parse("jdbc:mysql://127.0.0.1:3307/app?useSSL=false").config;
        assert_eq!(c.kind, DriverKind::MySql);
        assert_eq!((c.port, c.ssl_mode), (Some(3307), SslMode::Disable));
        let c = parse("jdbc:mariadb://h/app?sslMode=VERIFY_IDENTITY").config;
        assert_eq!(c.ssl_mode, SslMode::VerifyFull);
    }

    #[test]
    fn sql_server_properties_after_semicolons() {
        let r = parse(
            "jdbc:sqlserver://sql.corp:1444;databaseName=Sales;encrypt=true;trustServerCertificate=true",
        );
        let c = r.config;
        assert_eq!(c.kind, DriverKind::SqlServer);
        assert_eq!((c.host.as_str(), c.port), ("sql.corp", Some(1444)));
        assert_eq!(c.database.as_deref(), Some("Sales"));
        assert_eq!(c.ssl_mode, SslMode::Require);
        let r = parse("jdbc:sqlserver://h\\SQLEXPRESS;integratedSecurity=true");
        assert_eq!(
            r.notes.len(),
            2,
            "instance and Windows authentication: {:?}",
            r.notes
        );
    }

    #[test]
    fn sqlite_paths() {
        let c = parse("jdbc:sqlite:/data/app.db").config;
        assert_eq!(
            (c.kind, c.database.as_deref()),
            (DriverKind::Sqlite, Some("/data/app.db"))
        );
        assert_eq!(
            parse("jdbc:sqlite:file:/x/y.db?mode=ro")
                .config
                .database
                .as_deref(),
            Some("/x/y.db")
        );
        assert!(from_jdbc("jdbc:sqlite::memory:").is_err());
    }

    #[test]
    fn mongo_and_redis() {
        let c = parse("jdbc:mongodb://m1:27018/logs").config;
        assert_eq!((c.kind, c.port), (DriverKind::MongoDb, Some(27018)));
        let c = parse("jdbc:redis://[::1]:6380/2").config;
        assert_eq!(
            (c.kind, c.host.as_str(), c.port),
            (DriverKind::Redis, "::1", Some(6380))
        );
    }

    #[test]
    fn compatible_servers_are_recognised_from_the_driver_name_or_the_host() {
        let refined = |url: &str, hint: &str| {
            let mut c = parse(url).config;
            refine_product(&mut c, hint);
            c
        };
        let c = refined("jdbc:postgresql://crdb.internal/defaultdb", "cockroachdb");
        assert_eq!(c.product(), Product::CockroachDb);
        assert_eq!(
            c.port,
            Some(26257),
            "the product's own port when the URL has none"
        );
        assert_eq!(c.kind, DriverKind::Postgres);
        assert_eq!(
            refined("jdbc:postgresql://h/db", "yugabytedb").product(),
            Product::YugabyteDb
        );
        assert_eq!(
            refined("jdbc:postgresql://h/db", "timescaledb").product(),
            Product::TimescaleDb
        );
        assert_eq!(
            refined("jdbc:mysql://h:4000/db", "tidb").product(),
            Product::TiDb
        );
        // By host name alone, with TLS on as those services require.
        let c = refined("jdbc:postgresql://db.abc.supabase.co/postgres", "");
        assert_eq!(c.product(), Product::Supabase);
        assert_eq!(c.ssl_mode, Product::Supabase.default_ssl_mode());
        assert_eq!(
            refined("jdbc:postgresql://ep-x.neon.tech/db", "").product(),
            Product::Neon
        );
        assert_eq!(
            refined("jdbc:mysql://aws.connect.psdb.cloud/db", "").product(),
            Product::PlanetScale
        );
        // An explicit port or TLS choice in the URL stays.
        let c = refined("jdbc:postgresql://h:5555/db?sslmode=disable", "cockroachdb");
        assert_eq!((c.port, c.ssl_mode), (Some(5555), SslMode::Disable));
        // Plain servers stay plain.
        assert_eq!(
            refined("jdbc:postgresql://h/db", "postgresql").product(),
            Product::Postgres
        );
        assert_eq!(
            refined("jdbc:mysql://h/db", "mysql8").product(),
            Product::MySql
        );
    }

    #[test]
    fn unsupported_databases_say_which() {
        assert_eq!(
            from_jdbc("jdbc:oracle:thin:@//h:1521/XE").err().unwrap(),
            "Oracle is not supported yet"
        );
        assert!(from_jdbc("jdbc:clickhouse://h:8123/default").is_err());
        assert!(from_jdbc("not a url").is_err());
    }
}
