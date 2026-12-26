//! Savepoints in each database's own words: T-SQL has no `SAVEPOINT`.

use crate::DriverKind;

/// The statements around work that may have to be undone on its own inside an
/// open transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Savepoint {
    pub begin: String,
    /// Forget the savepoint, keeping the work. `None` where the database has
    /// nothing to release (SQL Server).
    pub release: Option<String>,
    /// Undo the work since `begin`; [`release`](Self::release) comes after.
    pub rollback: String,
}

impl Savepoint {
    /// `name` is a plain identifier (at most 32 characters in T-SQL).
    pub fn new(kind: DriverKind, name: &str) -> Self {
        if kind == DriverKind::SqlServer {
            Self {
                begin: format!("SAVE TRANSACTION {name}"),
                release: None,
                rollback: format!("ROLLBACK TRANSACTION {name}"),
            }
        } else {
            Self {
                begin: format!("SAVEPOINT {name}"),
                release: Some(format!("RELEASE SAVEPOINT {name}")),
                rollback: format!("ROLLBACK TO SAVEPOINT {name}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_server_has_its_own_words() {
        let s = Savepoint::new(DriverKind::SqlServer, "a");
        assert_eq!(s.begin, "SAVE TRANSACTION a");
        assert_eq!(s.release, None);
        assert_eq!(s.rollback, "ROLLBACK TRANSACTION a");
        let s = Savepoint::new(DriverKind::Postgres, "a");
        assert_eq!(s.rollback, "ROLLBACK TO SAVEPOINT a");
    }
}
