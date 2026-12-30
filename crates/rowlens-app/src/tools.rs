//! Tool tabs: views other than consoles (DDL viewer, ER diagram, schema
//! compare, sessions…) shown in the workspace's tab strip.
//!
//! A tool is any view that emits [`ToolEvent`]. Open one with
//! `Workspace::open_tool`; tools reach the database through the
//! [`ToolContext`] they are given when created.

use std::sync::Arc;

use gpui_kit::*;
use rowlens_config::SavedTool;
use rowlens_core::{Connection, DriverKind, Error};
use rowlens_sql::Dialect;

use crate::connections::Source;
use crate::databases::Databases;

/// What a tool asks of the workspace.
#[derive(Debug, Clone)]
pub enum ToolEvent {
    /// Put SQL in a console, optionally running it: a console of `target`
    /// (reused when `title` is `None`, else a new pinned tab named `title`),
    /// or the active console when there is no target.
    OpenInConsole {
        title: Option<String>,
        sql: String,
        run: bool,
        /// Where the SQL belongs. `None`: the active console (SQL that is
        /// not tied to a database, such as a bookmark).
        target: Option<ConsoleTarget>,
    },
    /// The tool's title changed.
    TitleChanged(SharedString),
    /// The tool started or stopped holding unsaved edits (closing it then
    /// asks for confirmation).
    DirtyChanged(bool),
}

/// One open tool tab.
pub struct ToolTab {
    /// Identity: opening a tool with the same key focuses the existing tab.
    pub key: String,
    pub title: SharedString,
    /// Connection slot this tool belongs to (if any).
    pub conn_id: Option<String>,
    /// Short connection badge shown on the tab (`(label, environment)`).
    pub conn_badge: Option<(SharedString, rowlens_core::Environment)>,
    /// `None`: restored from the last session, and built once it is shown and
    /// its connection is open.
    pub view: Option<AnyView>,
    /// How to open it again on the next start.
    pub saved: SavedTool,
    /// Holds unsaved edits: closing the tab asks first.
    pub dirty: bool,
    pub _subscription: Option<Subscription>,
}

/// What a tool needs to talk to the connected server.
/// The connection and database SQL from a tool is meant for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleTarget {
    /// Saved connection id; `None`: the connection the tool tab belongs to.
    pub conn_id: Option<String>,
    /// `None`: the connection's default database.
    pub database: Option<String>,
}

#[derive(Clone)]
pub struct ToolContext {
    pub source: Arc<Source>,
    pub databases: Entity<Databases>,
}

impl ToolContext {
    pub fn kind(&self) -> DriverKind {
        self.source.kind
    }

    pub fn dialect(&self) -> Dialect {
        dialect_of(self.source.kind)
    }

    /// Open a dedicated session (on `database`, or the configured one).
    pub async fn open(&self, database: Option<String>) -> Result<Arc<dyn Connection>, Error> {
        self.source
            .open_database(database)
            .await
            .map(|(conn, _)| conn)
    }
}

/// How the statements of a non-SQL database are written, `None` for SQL ones.
pub fn command_style(kind: DriverKind) -> Option<rowlens_sql::CommandStyle> {
    match kind {
        DriverKind::MongoDb => Some(rowlens_sql::CommandStyle::Json),
        DriverKind::Redis => Some(rowlens_sql::CommandStyle::Lines),
        _ => None,
    }
}

pub fn dialect_of(kind: DriverKind) -> Dialect {
    match kind {
        DriverKind::Postgres => Dialect::Postgres,
        DriverKind::MySql => Dialect::MySql,
        DriverKind::Sqlite => Dialect::Sqlite,
        DriverKind::SqlServer => Dialect::SqlServer,
        DriverKind::MongoDb | DriverKind::Redis => Dialect::Generic,
    }
}

/// Truncate `s` to at most `max` Unicode scalar values, appending `…` if cut.
pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s.to_owned()
    }
}

/// Collapse runs of whitespace to single spaces and truncate to `max` characters.
pub fn one_line(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(max.min(s.len()));
    let mut chars = 0;
    for word in s.split_whitespace() {
        if chars > 0 {
            if chars == max {
                out.push('…');
                return out;
            }
            out.push(' ');
            chars += 1;
        }
        for ch in word.chars() {
            if chars == max {
                out.push('…');
                return out;
            }
            out.push(ch);
            chars += 1;
        }
    }
    out
}

/// Case-insensitive substring check; `needle_lower` must already be lowercase.
/// Uses a zero-allocation byte scan when both strings are ASCII.
pub fn contains_ci(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        return h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    haystack.to_lowercase().contains(needle_lower)
}

/// Case-insensitive prefix check; `needle_lower` must already be lowercase.
pub fn starts_with_ci(haystack: &str, needle_lower: &str) -> bool {
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        return h.len() >= n.len() && h[..n.len()].eq_ignore_ascii_case(n);
    }
    haystack.to_lowercase().starts_with(needle_lower)
}

/// Case-insensitive suffix check; `needle_lower` must already be lowercase.
pub fn ends_with_ci(haystack: &str, needle_lower: &str) -> bool {
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        return h.len() >= n.len() && h[h.len() - n.len()..].eq_ignore_ascii_case(n);
    }
    haystack.to_lowercase().ends_with(needle_lower)
}

/// Case-insensitive ordering without allocating for ASCII.
pub fn cmp_ci(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        for (ab, bb) in a.bytes().zip(b.bytes()) {
            let ord = ab.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        return a.len().cmp(&b.len());
    }
    a.to_lowercase().cmp(&b.to_lowercase())
}
