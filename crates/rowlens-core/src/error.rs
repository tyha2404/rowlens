use std::fmt;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// The connection settings are invalid (bad URL, missing field...).
    #[error("invalid configuration: {0}")]
    Config(String),

    /// Could not establish or keep the connection to the server.
    #[error("connection failed: {0}")]
    Connect(String),

    /// The server rejected a query.
    #[error("{0}")]
    Query(QueryError),

    /// The query was cancelled by the user.
    #[error("query cancelled")]
    Cancelled,

    /// A grid save found the row changed or gone since it was loaded.
    #[error("{0}")]
    Conflict(String),

    /// The operation is not supported by this driver.
    #[error("not supported: {0}")]
    Unsupported(String),
}

/// Details of an error reported by the database server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError {
    pub message: String,
    /// Vendor error code (SQLSTATE for PostgreSQL / MySQL).
    pub code: Option<String>,
    /// 1-based character offset into the query text, when the server reports it.
    pub position: Option<u32>,
    pub detail: Option<String>,
    pub hint: Option<String>,
}

impl QueryError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            position: None,
            detail: None,
            hint: None,
        }
    }
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(code) = &self.code {
            write!(f, "[{code}] ")?;
        }
        f.write_str(&self.message)?;
        if let Some(detail) = &self.detail {
            write!(f, "\nDetail: {detail}")?;
        }
        if let Some(hint) = &self.hint {
            write!(f, "\nHint: {hint}")?;
        }
        Ok(())
    }
}

impl Error {
    /// One sentence for a toast or dialog: no vendor codes, common failures
    /// (constraints, locks, lost connections) said in plain words. The full
    /// text (`to_string`) stays for logs and the output panel.
    pub fn user_message(&self) -> String {
        match self {
            Error::Query(q) => {
                let plain = friendly_query_message(&q.message);
                match &q.hint {
                    Some(hint) => format!("{plain} {hint}"),
                    None => plain,
                }
            }
            Error::Connect(msg) => format!("Cannot reach the database server: {msg}"),
            Error::Cancelled => "The statement was cancelled.".into(),
            Error::Conflict(msg) => msg.clone(),
            Error::Config(msg) => format!("The connection settings are not valid: {msg}"),
            Error::Unsupported(msg) => format!("This database does not support that: {msg}"),
        }
    }
}

/// Plain-language version of a server message about a common failure;
/// anything else comes back as it was.
fn friendly_query_message(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    let after = |marker: &str| {
        lower
            .find(marker)
            .map(|at| message[at + marker.len()..].trim().to_owned())
            .filter(|rest| !rest.is_empty())
    };
    let with = |text: &str, what: Option<String>| match what {
        Some(what) => format!("{text} ({what})."),
        None => format!("{text}."),
    };
    if lower.contains("check constraint") {
        with(
            "A value breaks a CHECK rule of the table",
            after("check constraint failed:"),
        )
    } else if lower.contains("unique constraint")
        || lower.contains("duplicate key")
        || lower.contains("duplicate entry")
    {
        with(
            "That value already exists where it must be unique",
            after("unique constraint failed:"),
        )
    } else if lower.contains("not null constraint")
        || lower.contains("not-null constraint")
        || lower.contains("cannot be null")
    {
        with(
            "A required column was left empty (NOT NULL)",
            after("not null constraint failed:"),
        )
    } else if lower.contains("foreign key") {
        "The change points to a row that does not exist, or removes a row others \
         still point to (foreign key)."
            .into()
    } else if lower.contains("database is locked") || lower.contains("lock wait timeout") {
        "The database is busy: another connection holds a lock. Try again in a moment.".into()
    } else if lower.contains("deadlock") {
        "The change collided with another transaction (deadlock). Try again.".into()
    } else if lower.contains("readonly database") || lower.contains("read-only") {
        "The database is read-only, so nothing can be changed.".into()
    } else if lower.contains("disk is full") || lower.contains("no space left") {
        "The disk is full: free some space and try again.".into()
    } else {
        message.to_owned()
    }
}

#[cfg(test)]
mod user_message_tests {
    use super::*;

    fn query(code: &str, message: &str) -> Error {
        let mut q = QueryError::new(message);
        q.code = Some(code.into());
        Error::Query(q)
    }

    #[test]
    fn constraint_failures_lose_the_vendor_code() {
        let e = query(
            "275",
            "CHECK constraint failed: status IN ('new','paid','shipped')",
        );
        assert_eq!(
            e.user_message(),
            "A value breaks a CHECK rule of the table (status IN ('new','paid','shipped'))."
        );
        assert!(e.to_string().starts_with("[275]"));
        let e = query(
            "23505",
            "duplicate key value violates unique constraint \"u\"",
        );
        assert!(e.user_message().starts_with("That value already exists"));
        let e = query("1062", "Duplicate entry 'x' for key 'email'");
        assert!(e.user_message().starts_with("That value already exists"));
    }

    #[test]
    fn busy_and_unknown_messages() {
        let e = query("5", "database is locked");
        assert!(e.user_message().contains("busy"));
        let e = query("1", "no such table: t");
        assert_eq!(e.user_message(), "no such table: t");
        assert_eq!(
            Error::Cancelled.user_message(),
            "The statement was cancelled."
        );
    }
}
