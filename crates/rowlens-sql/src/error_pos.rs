//! Locate the culprit of a server error inside the statement when the server
//! reports no position (SQLite and MySQL never do; PostgreSQL sometimes not).

/// Byte offset of the name a server error message complains about, inside
/// `sql`. Knows the common "unknown table / column / syntax near" messages of
/// PostgreSQL, MySQL and SQLite. `None` when the message names nothing or the
/// name does not appear in `sql`.
pub fn error_position(sql: &str, message: &str) -> Option<usize> {
    let name = culprit(message)?;
    find_word(sql, &name)
}

/// The identifier or token a message is about.
fn culprit(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    // SQLite: `no such table: main.custmers`, `no such column: c.na`,
    // `no such function: foo`.
    for prefix in ["no such table:", "no such column:", "no such function:"] {
        if let Some(at) = lower.find(prefix) {
            let rest = message[at + prefix.len()..].trim();
            let word = rest
                .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
                .next()?;
            return Some(last_part(word));
        }
    }
    // SQLite: `near "FORM": syntax error`; MySQL: `... near 'FORM x' at line 1`.
    if let Some(at) = lower.find("near ") {
        let rest = &message[at + 5..];
        if let Some(quoted) = quoted(rest) {
            let first = quoted.split_whitespace().next()?;
            return Some(first.to_owned());
        }
    }
    // MySQL: `Table 'db.custmers' doesn't exist`, `Unknown column 'na' in ...`,
    // `Unknown table 'x'`. PostgreSQL: `relation "custmers" does not exist`,
    // `column "na" does not exist`, `function foo(integer) does not exist`.
    for marker in ["table ", "column ", "relation ", "function "] {
        if let Some(at) = lower.find(marker)
            && let Some(q) = quoted(&message[at + marker.len()..])
        {
            return Some(last_part(q));
        }
    }
    None
}

/// The text between the first pair of quotes (`"`, `'` or `` ` ``) right at
/// the start of `s` (after spaces).
fn quoted(s: &str) -> Option<&str> {
    let s = s.trim_start();
    let quote = s.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let body = &s[1..];
    let end = body.find(quote)?;
    Some(&body[..end])
}

/// `schema.table` / `alias.column` → the last part, quotes removed.
fn last_part(word: &str) -> String {
    word.rsplit('.')
        .next()
        .unwrap_or(word)
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | '[' | ']'))
        .to_owned()
}

/// First whole-word, case-insensitive occurrence of `word` in `sql`.
fn find_word(sql: &str, word: &str) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let is_ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let hay = sql.to_lowercase();
    let needle = word.to_lowercase();
    // Lowercasing can change byte lengths outside ASCII: only trust offsets
    // when it did not.
    if hay.len() != sql.len() {
        return sql.find(word);
    }
    let word_like = needle.chars().all(is_ident);
    let mut from = 0;
    while let Some(rel) = hay[from..].find(&needle) {
        let start = from + rel;
        let end = start + needle.len();
        let before = hay[..start].chars().next_back();
        let after = hay[end..].chars().next();
        if !word_like || (!before.is_some_and(is_ident) && !after.is_some_and(is_ident)) {
            return Some(start);
        }
        from = end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_unknown_table() {
        let sql = "SELECT * FROM custmers";
        assert_eq!(error_position(sql, "no such table: custmers"), Some(14));
        assert_eq!(
            error_position(sql, "[1] no such table: main.custmers"),
            Some(14)
        );
    }

    #[test]
    fn sqlite_unknown_column_skips_partial_words() {
        let sql = "select c.name, c.na from customers c";
        assert_eq!(error_position(sql, "no such column: c.na"), Some(17));
    }

    #[test]
    fn sqlite_syntax_near() {
        let sql = "SELECT * FORM t";
        assert_eq!(error_position(sql, r#"near "FORM": syntax error"#), Some(9));
    }

    #[test]
    fn mysql_messages() {
        let sql = "select * from custmers where nam = 1";
        assert_eq!(
            error_position(sql, "Table 'shop.custmers' doesn't exist"),
            Some(14)
        );
        assert_eq!(
            error_position(sql, "Unknown column 'nam' in 'where clause'"),
            Some(29)
        );
        assert_eq!(
            error_position(
                "selct 1",
                "You have an error in your SQL syntax; check the manual near 'selct 1' at line 1"
            ),
            Some(0)
        );
    }

    #[test]
    fn postgres_messages() {
        let sql = "SELECT * FROM custmers";
        assert_eq!(
            error_position(sql, r#"relation "custmers" does not exist"#),
            Some(14)
        );
    }

    #[test]
    fn unknown_messages_give_nothing() {
        assert_eq!(error_position("SELECT 1", "disk I/O error"), None);
        assert_eq!(error_position("SELECT 1", "no such table: other"), None);
    }
}
