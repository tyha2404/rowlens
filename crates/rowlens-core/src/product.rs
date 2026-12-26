//! The database product a connection points at.
//!
//! A [`DriverKind`] is the wire protocol and the driver that speaks it. A
//! [`Product`] is what the user picks in the connection dialog: several
//! products share one driver (CockroachDB, YugabyteDB, TimescaleDB, Supabase
//! and Neon all speak the PostgreSQL protocol; TiDB and PlanetScale speak
//! MySQL's), but each has its own default port, TLS policy and URL scheme.

use serde::{Deserialize, Serialize};

use crate::{DriverKind, SslMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Product {
    Postgres,
    CockroachDb,
    YugabyteDb,
    TimescaleDb,
    Supabase,
    Neon,
    MySql,
    TiDb,
    PlanetScale,
    Sqlite,
    SqlServer,
    MongoDb,
    Redis,
}

impl Product {
    /// Every product, in the order the connection dialog lists them.
    pub const ALL: [Product; 13] = [
        Product::Postgres,
        Product::MySql,
        Product::Sqlite,
        Product::SqlServer,
        Product::MongoDb,
        Product::Redis,
        Product::CockroachDb,
        Product::YugabyteDb,
        Product::TimescaleDb,
        Product::Supabase,
        Product::Neon,
        Product::TiDb,
        Product::PlanetScale,
    ];

    /// The driver that talks to this product.
    pub fn kind(self) -> DriverKind {
        match self {
            Product::Postgres
            | Product::CockroachDb
            | Product::YugabyteDb
            | Product::TimescaleDb
            | Product::Supabase
            | Product::Neon => DriverKind::Postgres,
            Product::MySql | Product::TiDb | Product::PlanetScale => DriverKind::MySql,
            Product::Sqlite => DriverKind::Sqlite,
            Product::SqlServer => DriverKind::SqlServer,
            Product::MongoDb => DriverKind::MongoDb,
            Product::Redis => DriverKind::Redis,
        }
    }

    /// The plain product of a driver, used when a saved connection does not
    /// say which product it is.
    pub fn plain(kind: DriverKind) -> Product {
        match kind {
            DriverKind::Postgres => Product::Postgres,
            DriverKind::MySql => Product::MySql,
            DriverKind::Sqlite => Product::Sqlite,
            DriverKind::SqlServer => Product::SqlServer,
            DriverKind::MongoDb => Product::MongoDb,
            DriverKind::Redis => Product::Redis,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Product::Postgres => "PostgreSQL",
            Product::CockroachDb => "CockroachDB",
            Product::YugabyteDb => "YugabyteDB",
            Product::TimescaleDb => "TimescaleDB",
            Product::Supabase => "Supabase",
            Product::Neon => "Neon",
            Product::MySql => "MySQL / MariaDB",
            Product::TiDb => "TiDB",
            Product::PlanetScale => "PlanetScale",
            Product::Sqlite => "SQLite",
            Product::SqlServer => "SQL Server",
            Product::MongoDb => "MongoDB",
            Product::Redis => "Redis",
        }
    }

    pub fn default_port(self) -> Option<u16> {
        match self {
            Product::CockroachDb => Some(26257),
            Product::YugabyteDb => Some(5433),
            Product::TiDb => Some(4000),
            other => other.kind().default_port(),
        }
    }

    /// TLS policy a new connection to this product starts with. Hosted
    /// services refuse plain connections, so they start at `require`.
    pub fn default_ssl_mode(self) -> SslMode {
        match self {
            Product::Supabase | Product::Neon | Product::PlanetScale => SslMode::Require,
            // These servers listen in plain text by default; TLS is opt-in.
            Product::MongoDb | Product::Redis => SslMode::Disable,
            _ => SslMode::default(),
        }
    }

    /// User name shown as a placeholder in the dialog.
    pub fn default_user(self) -> Option<&'static str> {
        match self {
            Product::Postgres => Some("postgres"),
            Product::CockroachDb | Product::TiDb | Product::MySql => Some("root"),
            Product::YugabyteDb => Some("yugabyte"),
            Product::TimescaleDb | Product::Supabase => Some("postgres"),
            Product::SqlServer => Some("sa"),
            Product::Neon
            | Product::PlanetScale
            | Product::Sqlite
            | Product::MongoDb
            | Product::Redis => None,
        }
    }

    /// Database name shown as a placeholder in the dialog.
    pub fn default_database(self) -> &'static str {
        match self {
            Product::Postgres | Product::TimescaleDb | Product::Supabase => "postgres",
            Product::CockroachDb => "defaultdb",
            Product::YugabyteDb => "yugabyte",
            Product::Neon => "neondb",
            Product::TiDb => "test",
            Product::MySql | Product::PlanetScale => "database",
            Product::Sqlite => "/path/to/database.db",
            Product::SqlServer => "master",
            Product::MongoDb => "test",
            Product::Redis => "0",
        }
    }

    /// A URL of this product as [`crate::ConnectionConfig::from_url`] reads it,
    /// shown as the example in the connection form.
    pub fn example_url(self) -> &'static str {
        match self {
            Product::Postgres => "postgres://user:password@host:5432/db?sslmode=require",
            Product::CockroachDb => "cockroachdb://user:password@host:26257/defaultdb",
            Product::YugabyteDb => "yugabytedb://user:password@host:5433/yugabyte",
            Product::TimescaleDb => "timescaledb://user:password@host:5432/db",
            Product::Supabase => "supabase://user:password@host:5432/postgres",
            Product::Neon => "neon://user:password@host:5432/neondb",
            Product::MySql => "mysql://user:password@host:3306/db",
            Product::TiDb => "tidb://user:password@host:4000/db",
            Product::PlanetScale => "planetscale://user:password@host:3306/db",
            Product::Sqlite => "sqlite:///path/to/database.db",
            Product::SqlServer => "sqlserver://user:password@host:1433/master",
            Product::MongoDb => "mongodb://user:password@host:27017/db",
            Product::Redis => "redis://:password@host:6379/0",
        }
    }

    /// One line of advice shown under the Type field, for the products that
    /// have a catch.
    pub fn hint(self) -> Option<&'static str> {
        match self {
            Product::CockroachDb => Some(
                "PostgreSQL protocol. A local `cockroach start-single-node --insecure` needs SSL mode `disable`.",
            ),
            Product::YugabyteDb => Some("PostgreSQL protocol (YSQL), default port 5433."),
            Product::TimescaleDb => Some("PostgreSQL with the timescaledb extension."),
            Product::Supabase => Some(
                "Use the host from Project Settings → Database. The pooler (port 6543) does not support every session feature.",
            ),
            Product::Neon => Some(
                "Neon requires TLS. A pooled host (`-pooler`) does not support session-level settings.",
            ),
            Product::TiDb => Some("MySQL protocol, default port 4000. TiDB Cloud requires TLS."),
            Product::PlanetScale => Some(
                "PlanetScale requires TLS. Foreign keys and some DDL depend on the branch settings.",
            ),
            Product::SqlServer => Some(
                "TDS over TLS. A local container with a self-signed certificate needs SSL mode `require`.",
            ),
            Product::MongoDb => Some(
                "Statements are JSON command documents, e.g. {\"find\": \"users\", \"filter\": {}, \"limit\": 20}.",
            ),
            Product::Redis => Some(
                "Statements are Redis commands, e.g. GET key. `VIEW key` shows any key by its type. Database is the number (0–15).",
            ),
            _ => None,
        }
    }

    /// URL scheme written by [`crate::ConnectionConfig::to_url`].
    pub fn url_scheme(self) -> &'static str {
        match self {
            Product::Postgres => "postgres",
            Product::CockroachDb => "cockroachdb",
            Product::YugabyteDb => "yugabytedb",
            Product::TimescaleDb => "timescaledb",
            Product::Supabase => "supabase",
            Product::Neon => "neon",
            Product::MySql => "mysql",
            Product::TiDb => "tidb",
            Product::PlanetScale => "planetscale",
            Product::Sqlite => "sqlite",
            Product::SqlServer => "sqlserver",
            Product::MongoDb => "mongodb",
            Product::Redis => "redis",
        }
    }

    /// Product for a URL scheme, including the spellings other tools use.
    pub fn from_scheme(scheme: &str) -> Option<Product> {
        Some(match scheme.to_ascii_lowercase().as_str() {
            "postgres" | "postgresql" => Product::Postgres,
            "cockroachdb" | "cockroach" => Product::CockroachDb,
            "yugabytedb" | "yugabyte" => Product::YugabyteDb,
            "timescaledb" | "timescale" => Product::TimescaleDb,
            "supabase" => Product::Supabase,
            "neon" => Product::Neon,
            "mysql" | "mariadb" => Product::MySql,
            "tidb" => Product::TiDb,
            "planetscale" => Product::PlanetScale,
            "sqlite" => Product::Sqlite,
            "sqlserver" | "mssql" => Product::SqlServer,
            "mongodb" | "mongo" => Product::MongoDb,
            "redis" => Product::Redis,
            _ => return None,
        })
    }

    /// Guess the product from what a server reports about itself
    /// (`version()` on PostgreSQL protocol servers, `VERSION()` on MySQL
    /// ones), so a connection saved as plain PostgreSQL still shows up as
    /// CockroachDB. `None` when the text names no known product.
    pub fn detect(kind: DriverKind, server_version: &str) -> Option<Product> {
        let v = server_version.to_ascii_lowercase();
        match kind {
            DriverKind::Postgres if v.contains("cockroachdb") => Some(Product::CockroachDb),
            DriverKind::Postgres if v.contains("yugabytedb") || v.contains("-yb-") => {
                Some(Product::YugabyteDb)
            }
            DriverKind::MySql if v.contains("tidb") => Some(Product::TiDb),
            _ => None,
        }
    }
}

impl std::fmt::Display for Product {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.display_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_product_maps_to_a_driver_and_round_trips_its_scheme() {
        for p in Product::ALL {
            assert_eq!(Product::from_scheme(p.url_scheme()), Some(p), "{p}");
            assert!(DriverKind::ALL.contains(&p.kind()), "{p}");
        }
    }

    #[test]
    fn all_lists_each_product_once() {
        let mut seen = std::collections::HashSet::new();
        for p in Product::ALL {
            assert!(seen.insert(p), "{p} listed twice");
        }
    }

    #[test]
    fn compatible_products_use_the_driver_of_their_protocol() {
        assert_eq!(Product::CockroachDb.kind(), DriverKind::Postgres);
        assert_eq!(Product::Supabase.kind(), DriverKind::Postgres);
        assert_eq!(Product::TiDb.kind(), DriverKind::MySql);
        assert_eq!(Product::PlanetScale.kind(), DriverKind::MySql);
    }

    #[test]
    fn plain_is_the_product_that_shares_the_drivers_name() {
        for kind in DriverKind::ALL {
            assert_eq!(Product::plain(kind).kind(), kind);
        }
    }

    #[test]
    fn example_urls_name_their_product() {
        for product in Product::ALL {
            let url = product.example_url();
            let config = crate::ConnectionConfig::from_url(url)
                .unwrap_or_else(|e| panic!("{product}: {url}: {e}"));
            assert_eq!(config.product(), product, "{url}");
            if product.kind().is_networked() {
                assert!(!config.host.is_empty(), "{url} names a host");
                assert_eq!(config.port, product.default_port(), "{url} shows the port");
            } else {
                assert_eq!(config.database.as_deref(), Some(product.default_database()));
            }
        }
    }

    #[test]
    fn products_have_their_own_ports() {
        assert_eq!(Product::CockroachDb.default_port(), Some(26257));
        assert_eq!(Product::YugabyteDb.default_port(), Some(5433));
        assert_eq!(Product::TiDb.default_port(), Some(4000));
        assert_eq!(Product::Postgres.default_port(), Some(5432));
        assert_eq!(Product::Sqlite.default_port(), None);
    }

    #[test]
    fn hosted_services_start_with_tls_required() {
        for p in [Product::Supabase, Product::Neon, Product::PlanetScale] {
            assert_eq!(p.default_ssl_mode(), SslMode::Require, "{p}");
        }
        assert_eq!(Product::Postgres.default_ssl_mode(), SslMode::default());
    }

    #[test]
    fn detects_products_from_the_server_version() {
        assert_eq!(
            Product::detect(
                DriverKind::Postgres,
                "CockroachDB CCL v24.1.0 (x86_64-pc-linux-gnu)"
            ),
            Some(Product::CockroachDb)
        );
        assert_eq!(
            Product::detect(DriverKind::MySql, "8.0.11-TiDB-v7.5.0"),
            Some(Product::TiDb)
        );
        assert_eq!(
            Product::detect(DriverKind::Postgres, "PostgreSQL 17.2 on x86_64"),
            None
        );
        // A product name only counts on the protocol that product speaks.
        assert_eq!(Product::detect(DriverKind::MySql, "CockroachDB"), None);
    }
}
