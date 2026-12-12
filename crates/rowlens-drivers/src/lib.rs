//! Database drivers implementing [`rowlens_core::Driver`].

use std::sync::Arc;

use rowlens_core::{Driver, DriverKind};

pub mod admin;
pub mod dashboard;
pub mod explain;
#[cfg(feature = "mongodb")]
pub mod mongodb;
#[cfg(feature = "mysql")]
pub mod mysql;
#[cfg(feature = "postgres")]
pub mod postgres;
#[cfg(feature = "redis")]
pub mod redis;
pub mod registry;
#[cfg(feature = "sqlite")]
pub mod sqlite;
#[cfg(feature = "sqlserver")]
pub mod sqlserver;
#[cfg(feature = "tls")]
mod tls;

/// Make `ring` the process-wide rustls provider. Some dependencies (SQL Server's
/// `tiberius`) also compile `aws-lc-rs`; with two providers present, clients that
/// do not choose one explicitly (`mysql_async`) would panic on their first TLS
/// handshake. Installed once; a provider set earlier by the host is kept.
#[cfg(feature = "tls")]
pub fn install_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // rustls 0.23.48 deprecated the ring provider for lacking post-quantum
        // key exchange. It is still the provider this app ships: it needs no C
        // toolchain, unlike aws-lc-rs, which a dependency compiles in anyway.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let _ = provider.install_default();
    });
}

/// Return the driver for a database kind, if it is compiled in.
pub fn driver_for(kind: DriverKind) -> Option<Arc<dyn Driver>> {
    #[cfg(feature = "tls")]
    install_crypto_provider();
    match kind {
        #[cfg(feature = "postgres")]
        DriverKind::Postgres => Some(Arc::new(postgres::PostgresDriver)),
        #[cfg(feature = "mysql")]
        DriverKind::MySql => Some(Arc::new(mysql::MySqlDriver)),
        #[cfg(feature = "sqlite")]
        DriverKind::Sqlite => Some(Arc::new(sqlite::SqliteDriver)),
        #[cfg(feature = "sqlserver")]
        DriverKind::SqlServer => Some(Arc::new(sqlserver::SqlServerDriver)),
        #[cfg(feature = "mongodb")]
        DriverKind::MongoDb => Some(Arc::new(mongodb::MongoDriver)),
        #[cfg(feature = "redis")]
        DriverKind::Redis => Some(Arc::new(redis::RedisDriver)),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

#[cfg(feature = "ssh")]
pub mod ssh;

/// Fill [`rowlens_core::ColumnInfo::foreign_key`] from the foreign keys of the
/// same schema. Each column of a composite key points at its matching target
/// column; a column in several keys keeps the first one (by constraint name).
#[cfg(any(
    feature = "postgres",
    feature = "mysql",
    feature = "sqlite",
    feature = "sqlserver"
))]
pub(crate) fn attach_foreign_keys(
    columns: &mut [rowlens_core::ColumnInfo],
    fks: &[rowlens_core::ForeignKeyInfo],
) {
    for column in columns.iter_mut() {
        column.foreign_key = fks
            .iter()
            .filter(|fk| fk.source_table == column.table && fk.source_column == column.name)
            .min_by(|a, b| a.constraint_name.cmp(&b.constraint_name))
            .map(|fk| rowlens_core::ForeignKeyRef {
                target_schema: fk.target_schema.clone(),
                target_table: fk.target_table.clone(),
                target_column: fk.target_column.clone(),
            });
    }
}

/// Run `list_foreign_keys` for [`attach_foreign_keys`]; a failure (missing
/// privilege...) leaves the columns without references instead of failing
/// the column listing.
#[cfg(any(
    feature = "postgres",
    feature = "mysql",
    feature = "sqlite",
    feature = "sqlserver"
))]
pub(crate) async fn with_foreign_keys(
    conn: &dyn rowlens_core::Connection,
    schema: &str,
    mut columns: Vec<rowlens_core::ColumnInfo>,
) -> Vec<rowlens_core::ColumnInfo> {
    match conn.list_foreign_keys(schema).await {
        Ok(fks) => attach_foreign_keys(&mut columns, &fks),
        Err(e) => tracing::warn!("cannot list foreign keys of {schema}: {e}"),
    }
    columns
}

/// Open a connection, through `tunnel` when given (the connection then keeps
/// the tunnel alive).
pub async fn connect(
    config: &rowlens_core::ConnectionConfig,
    #[cfg(feature = "ssh")] tunnel: Option<Arc<ssh::Tunnel>>,
) -> rowlens_core::Result<Arc<dyn rowlens_core::Connection>> {
    let driver = driver_for(config.kind).ok_or_else(|| {
        rowlens_core::Error::Unsupported(format!("{} driver is not compiled in", config.kind))
    })?;
    #[cfg(feature = "ssh")]
    if let Some(tunnel) = tunnel {
        let inner = driver.connect(&ssh::through(config, &tunnel)).await?;
        return Ok(Arc::new(ssh::Tunneled {
            inner,
            _tunnel: tunnel,
        }));
    }
    driver.connect(config).await
}
