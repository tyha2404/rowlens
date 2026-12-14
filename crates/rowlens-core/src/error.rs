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
                // SQL Server's REFERENCE conflicts never say "foreign key",
                // so the summary is tried first.
                let mut text = foreign_key_summary(&q.message, q.detail.as_deref())
                    .unwrap_or_else(|| friendly_query_message(&q.message));
                // A plain sentence is not enough to fix a problem: keep what
                // the server said (constraint, table, key) under it.
                if text != q.message {
                    text.push_str(&format!("\nServer: {}", q.message));
                }
                if let Some(detail) = &q.detail {
                    text.push_str(&format!("\nDetail: {detail}"));
                }
                if let Some(hint) = &q.hint {
                    text.push_str(&format!("\nHint: {hint}"));
                }
                text
            }
            Error::Connect(msg) => format!("Cannot reach the database server: {msg}"),
            Error::Cancelled => "The statement was cancelled.".into(),
            Error::Conflict(msg) => msg.clone(),
            Error::Config(msg) => format!("The connection settings are not valid: {msg}"),
            Error::Unsupported(msg) => format!("This database does not support that: {msg}"),
        }
    }
}

/// The text between `open` and `close` after the first `after` in `text`.
fn quoted(text: &str, after: &str, open: char, close: char) -> Option<String> {
    let rest = &text[text.find(after)? + after.len()..];
    let rest = &rest[rest.find(open)? + open.len_utf8()..];
    Some(rest[..rest.find(close)?].to_owned())
}

/// A foreign-key failure said with the tables involved (PostgreSQL, MySQL /
/// MariaDB and SQL Server name them; SQLite does not).
fn foreign_key_summary(message: &str, detail: Option<&str>) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    if lower.contains("violates foreign key constraint") {
        let constraint = quoted(message, "foreign key constraint", '"', '"')?;
        let table = quoted(message, "on table", '"', '"')?;
        let detail = detail.unwrap_or_default();
        return Some(if lower.starts_with("update or delete") {
            let child = quoted(message, &format!("\"{constraint}\" on table"), '"', '"')
                .or_else(|| quoted(detail, "from table", '"', '"'))?;
            format!(
                "Cannot delete or change a row of \"{table}\": rows of \"{child}\" still \
                 reference it (foreign key \"{constraint}\"). Delete or update those rows \
                 first."
            )
        } else {
            let parent = quoted(detail, "in table", '"', '"');
            let parent = parent.map_or_else(String::new, |p| format!(" \"{p}\""));
            format!(
                "Cannot save a row of \"{table}\": it points to a row that does not exist in \
                 the referenced table{parent} (foreign key \"{constraint}\")."
            )
        });
    }
    if lower.contains("foreign key constraint fails") {
        let inner = &message[lower.find("foreign key constraint fails")?..];
        let child = quoted(inner, "(", '`', '`')
            .and_then(|db| {
                quoted(inner, &format!("`{db}`."), '`', '`').map(|t| format!("{db}.{t}"))
            })
            .or_else(|| quoted(inner, "(", '`', '`'))?;
        let constraint = quoted(inner, "CONSTRAINT", '`', '`').unwrap_or_default();
        let parent = quoted(inner, "REFERENCES", '`', '`').unwrap_or_default();
        let columns = quoted(inner, "FOREIGN KEY", '(', ')').unwrap_or_default();
        let columns = columns.replace('`', "");
        return Some(if lower.contains("delete or update a parent") {
            format!(
                "Cannot delete or change a row of \"{parent}\": rows of \"{child}\" still \
                 reference it (foreign key `{constraint}` on {columns}). Delete or update \
                 those rows first."
            )
        } else {
            format!(
                "Cannot save a row of \"{child}\": column(s) {columns} point to a row that does \
                 not exist in \"{parent}\" (foreign key `{constraint}`)."
            )
        });
    }
    // Only REFERENCE / FOREIGN KEY conflicts: a CHECK conflict is not one.
    if lower.contains("conflicted with the")
        && (lower.contains("reference constraint") || lower.contains("foreign key constraint"))
    {
        let constraint = quoted(message, "constraint", '"', '"')?;
        let table = quoted(message, "table", '"', '"')?;
        let column = quoted(message, "column", '\'', '\'').unwrap_or_default();
        return Some(if lower.contains("reference constraint") {
            format!(
                "Cannot delete or change this row: table \"{table}\" still references it \
                 through column {column} (foreign key \"{constraint}\"). Delete or update \
                 those rows first."
            )
        } else {
            format!(
                "Cannot save this row: column {column} must match an existing row of \
                 \"{table}\" (foreign key \"{constraint}\")."
            )
        });
    }
    None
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
         still point to (foreign key). The database did not say which table."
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
            "A value breaks a CHECK rule of the table (status IN ('new','paid','shipped')).\n\
             Server: CHECK constraint failed: status IN ('new','paid','shipped')"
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

    #[test]
    fn foreign_key_errors_name_the_tables() {
        let mut q = QueryError::new(
            "update or delete on table \"users\" violates foreign key constraint \
             \"orders_user_fk\" on table \"orders\"",
        );
        q.detail = Some("Key (id)=(3) is still referenced from table \"orders\".".into());
        let m = Error::Query(q).user_message();
        assert!(
            m.contains("\"users\"") && m.contains("\"orders\"") && m.contains("orders_user_fk")
        );
        assert!(m.contains("Detail: Key (id)=(3)"));

        let mut q = QueryError::new(
            "insert or update on table \"orders\" violates foreign key constraint \"orders_user_fk\"",
        );
        q.detail = Some("Key (user_id)=(9) is not present in table \"users\".".into());
        let m = Error::Query(q).user_message();
        assert!(m.contains("\"orders\"") && m.contains("\"users\""));

        let e = query(
            "1451",
            "Cannot delete or update a parent row: a foreign key constraint fails \
             (`shop`.`orders`, CONSTRAINT `fk_user` FOREIGN KEY (`user_id`) REFERENCES `users` (`id`))",
        );
        let m = e.user_message();
        assert!(m.contains("\"users\"") && m.contains("shop.orders") && m.contains("fk_user"));
        assert!(m.contains("(foreign key `fk_user` on user_id)"), "{m}");

        let e = query(
            "547",
            "The DELETE statement conflicted with the REFERENCE constraint \"FK_o_u\". The conflict \
             occurred in database \"shop\", table \"dbo.orders\", column 'user_id'.",
        );
        let m = e.user_message();
        assert!(m.contains("dbo.orders") && m.contains("FK_o_u") && m.contains("user_id"));

        let e = query(
            "547",
            "The INSERT statement conflicted with the CHECK constraint \"CK_qty\". The conflict \
             occurred in database \"shop\", table \"dbo.orders\", column 'qty'.",
        );
        assert!(e.user_message().starts_with("A value breaks a CHECK rule"));
        // The summary itself names them, not only the server line.
        assert!(
            m.starts_with(
                "Cannot delete or change this row: table \"dbo.orders\" still \
                 references it through column user_id (foreign key \"FK_o_u\")"
            ),
            "{m}"
        );
    }
}
