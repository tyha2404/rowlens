use std::ops::Range;

use crate::lexer::{Lexer, Token, TokenKind};
use crate::{Dialect, line_col};

/// One statement of a script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    /// Statement text without surrounding whitespace or its delimiter.
    pub text: String,
    /// Byte range of `text` in the original script.
    pub range: Range<usize>,
}

/// Split a script into statements.
///
/// Delimiters inside strings, quoted identifiers, comments and PostgreSQL
/// dollar quotes are ignored. `BEGIN … END` bodies of `CREATE TRIGGER /
/// PROCEDURE / FUNCTION` are kept whole, MySQL `DELIMITER xx` lines are
/// honoured, and T-SQL `GO` lines end a batch. Statements made only of comments are dropped.
pub fn split(sql: &str, dialect: Dialect) -> Vec<Statement> {
    let mut out = Vec::new();
    let mut lexer = Lexer::new(sql, dialect);
    let mut delimiter = String::from(";");
    let mut current = StatementState::new(0);

    while let Some(token) = lexer.next() {
        // MySQL client command: `DELIMITER $$` on its own line.
        if dialect == Dialect::MySql
            && !current.has_code
            && token.is_word(sql, "delimiter")
            && sql[token.range.end..].starts_with([' ', '\t'])
        {
            let line_end = sql[token.range.end..]
                .find('\n')
                .map(|i| token.range.end + i)
                .unwrap_or(sql.len());
            let new = sql[token.range.end..line_end].trim();
            if !new.is_empty() {
                delimiter = new.to_owned();
            }
            lexer.set_position(line_end);
            current = StatementState::new(line_end);
            continue;
        }

        // T-SQL client command: `GO` (or `GO 5`) alone on its line ends a batch.
        if dialect == Dialect::SqlServer && token.is_word(sql, "go") && alone_on_line(sql, &token) {
            current.finish(sql, token.range.start, &mut out);
            let line_end = sql[token.range.end..]
                .find('\n')
                .map(|i| token.range.end + i)
                .unwrap_or(sql.len());
            lexer.set_position(line_end);
            current = StatementState::new(line_end);
            continue;
        }

        if let Some(at) = delimiter_position(sql, &token, &delimiter)
            && (delimiter != ";" || !current.body.in_body())
        {
            current.finish(sql, at, &mut out);
            let after = at + delimiter.len();
            lexer.set_position(after);
            current = StatementState::new(after);
            continue;
        }

        current.push(sql, &token);
    }
    current.finish(sql, sql.len(), &mut out);
    out
}

/// Whether `token` is the only thing on its line, apart from an optional
/// repeat count (`GO 3`) and a `--` comment.
fn alone_on_line(sql: &str, token: &Token) -> bool {
    let line_start = sql[..token.range.start].rfind('\n').map_or(0, |i| i + 1);
    if !sql[line_start..token.range.start].trim().is_empty() {
        return false;
    }
    let line_end = sql[token.range.end..]
        .find('\n')
        .map_or(sql.len(), |i| token.range.end + i);
    let rest = sql[token.range.end..line_end].trim();
    let rest = rest.split("--").next().unwrap_or("").trim();
    rest.is_empty() || rest.bytes().all(|b| b.is_ascii_digit())
}

/// Where `delimiter` starts in this token, if it does. A custom delimiter can
/// be glued to a word (`END$$`), since `$` is a word character.
fn delimiter_position(sql: &str, token: &Token, delimiter: &str) -> Option<usize> {
    match token.kind {
        TokenKind::Punct | TokenKind::Word if sql[token.range.start..].starts_with(delimiter) => {
            Some(token.range.start)
        }
        TokenKind::Word if delimiter != ";" => token
            .text(sql)
            .find(delimiter)
            .map(|i| token.range.start + i),
        _ => None,
    }
}

/// Follows the words of one statement to know when a `;` is inside the body
/// of a trigger, procedure, function or event instead of at its end.
#[derive(Debug, Clone, Default)]
pub struct BodyTracker {
    /// Leading keywords, used to detect routine bodies.
    leading: Vec<String>,
    is_routine: bool,
    depth: u32,
    /// Previous significant word, uppercased.
    prev_word: String,
}

impl BodyTracker {
    /// The next word of the statement.
    pub fn word(&mut self, word: &str) {
        let word = word.to_ascii_uppercase();
        if self.leading.len() < 6 {
            self.leading.push(word.clone());
            if self.leading[0] == "CREATE"
                && matches!(
                    word.as_str(),
                    "TRIGGER" | "PROCEDURE" | "FUNCTION" | "EVENT"
                )
            {
                self.is_routine = true;
            }
        }

        if self.is_routine {
            match word.as_str() {
                "CASE" if self.prev_word == "END" => {} // `END CASE`
                "BEGIN" | "CASE" => self.depth += 1,
                // `END IF`, `END LOOP`... close constructs we never counted.
                "IF" | "LOOP" | "WHILE" | "REPEAT" if self.prev_word == "END" => {
                    self.depth += 1; // undo the decrement below
                }
                "END" => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
        }
        self.prev_word = word;
    }

    /// Anything else that is not a comment or a space.
    pub fn other(&mut self) {
        self.prev_word.clear();
    }

    /// Whether a `;` here belongs to a body.
    pub fn in_body(&self) -> bool {
        self.depth > 0
    }

    /// The first words of the statement, uppercased.
    pub fn leading(&self) -> &[String] {
        &self.leading
    }
}

/// Tracks the statement being collected.
struct StatementState {
    start: usize,
    has_code: bool,
    body: BodyTracker,
}

impl StatementState {
    fn new(start: usize) -> Self {
        Self {
            start,
            has_code: false,
            body: BodyTracker::default(),
        }
    }

    fn push(&mut self, sql: &str, token: &Token) {
        if token.is_trivia() {
            return;
        }
        self.has_code = true;
        if token.kind == TokenKind::Word {
            self.body.word(token.text(sql));
        } else {
            self.body.other();
        }
    }

    fn finish(&self, sql: &str, end: usize, out: &mut Vec<Statement>) {
        if !self.has_code {
            return;
        }
        let raw = &sql[self.start..end];
        let lead = raw.len() - raw.trim_start().len();
        let text = raw.trim();
        let start = self.start + lead;
        out.push(Statement {
            text: text.to_owned(),
            range: start..start + text.len(),
        });
    }
}

/// The statement to run for a cursor at byte `offset`:
/// the one containing the cursor, else one on the cursor's line, else the
/// nearest one above.
pub fn statement_at(sql: &str, offset: usize, dialect: Dialect) -> Option<Statement> {
    let statements = split(sql, dialect);
    if let Some(s) = statements
        .iter()
        .find(|s| s.range.start <= offset && offset <= s.range.end)
    {
        return Some(narrow_to_block(s, offset, dialect));
    }
    let line = line_col(sql, offset).0;
    let on_line = |s: &&Statement| {
        line_col(sql, s.range.end).0 == line || line_col(sql, s.range.start).0 == line
    };
    if let Some(s) = statements
        .iter()
        .rev()
        .filter(|s| s.range.end <= offset)
        .find(on_line)
    {
        return Some(s.clone());
    }
    if let Some(s) = statements
        .iter()
        .filter(|s| s.range.start >= offset)
        .find(on_line)
    {
        return Some(s.clone());
    }
    statements.into_iter().rev().find(|s| s.range.end <= offset)
}

/// Words that start a new statement when they open a line after a blank
/// line (so `SELECT 1⏎⏎SELECT 2` without `;` runs one query, not both).
const STATEMENT_STARTS: &[&str] = &[
    "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "ALTER", "DROP", "TRUNCATE", "WITH",
    "EXPLAIN", "SHOW", "GRANT", "REVOKE", "MERGE", "CALL", "SET", "VACUUM", "ANALYZE",
];

/// Words after which a statement clearly goes on (a blank line after them
/// is formatting, not the end of the statement).
const CONTINUES: &[&str] = &[
    "AS",
    "UNION",
    "ALL",
    "EXCEPT",
    "INTERSECT",
    "AND",
    "OR",
    "ON",
    "WHERE",
    "FROM",
    "JOIN",
    "SELECT",
    "THEN",
    "ELSE",
    "BY",
    "SET",
    "VALUES",
    "INTO",
    "NOT",
    "IN",
];

/// Within a statement that has no `;` between its parts, the part separated
/// by blank lines that holds the cursor. Statements with bodies (`BEGIN`,
/// dollar-quoted) or blank lines inside parentheses are returned whole.
fn narrow_to_block(stmt: &Statement, offset: usize, dialect: Dialect) -> Statement {
    let text = &stmt.text;
    let tokens: Vec<Token> = Lexer::new(text, dialect).collect();
    let is_body = tokens.iter().any(|t| {
        (t.kind == TokenKind::Word && t.text(text).eq_ignore_ascii_case("BEGIN"))
            || (t.kind == TokenKind::String && t.text(text).starts_with('$'))
    });
    if is_body {
        return stmt.clone();
    }
    let blank =
        |t: &Token| t.kind == TokenKind::Whitespace && t.text(text).matches('\n').count() >= 2;
    let mut cuts = Vec::new(); // (end of previous block, start of next)
    let mut depth = 0i32;
    let mut prev: Option<&Token> = None;
    let mut block_starts_with_with = false;
    for (i, t) in tokens.iter().enumerate() {
        match t.text(text) {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ => {}
        }
        if depth == 0 && blank(t) {
            let next = tokens[i + 1..].iter().find(|t| !t.is_trivia());
            let starts = next.is_some_and(|n| {
                n.kind == TokenKind::Word
                    && STATEMENT_STARTS
                        .iter()
                        .any(|w| n.text(text).eq_ignore_ascii_case(w))
            });
            let goes_on = prev.is_some_and(|p| {
                let w = p.text(text);
                matches!(w, "," | "(" | "=" | "+" | "-" | "*" | "/")
                    || CONTINUES.iter().any(|c| w.eq_ignore_ascii_case(c))
                    // `WITH x AS (…)` then the main query.
                    || (block_starts_with_with && w == ")")
            });
            if let (true, false, Some(p), Some(n)) = (starts, goes_on, prev, next) {
                cuts.push((p.range.end, n.range.start));
                block_starts_with_with = n.text(text).eq_ignore_ascii_case("WITH");
            }
        }
        if !t.is_trivia() {
            if prev.is_none() {
                block_starts_with_with = t.text(text).eq_ignore_ascii_case("WITH");
            }
            prev = Some(t);
        }
    }
    if cuts.is_empty() {
        return stmt.clone();
    }
    let local = offset.saturating_sub(stmt.range.start);
    let mut start = 0;
    let mut end = text.len();
    for &(prev_end, next_start) in &cuts {
        if local >= next_start {
            start = next_start;
        } else {
            end = prev_end;
            break;
        }
    }
    Statement {
        text: text[start..end].to_owned(),
        range: stmt.range.start + start..stmt.range.start + end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(sql: &str, dialect: Dialect) -> Vec<String> {
        split(sql, dialect).into_iter().map(|s| s.text).collect()
    }

    #[test]
    fn simple_script() {
        assert_eq!(
            texts("SELECT 1;\n\n  SELECT 2 ;SELECT 3", Dialect::Generic),
            ["SELECT 1", "SELECT 2", "SELECT 3"]
        );
    }

    #[test]
    fn ranges_point_into_the_source() {
        let sql = "  SELECT 1;\n-- note\nSELECT 2;";
        for s in split(sql, Dialect::Generic) {
            assert_eq!(&sql[s.range.clone()], s.text);
        }
    }

    #[test]
    fn ignores_delimiters_in_strings_comments_identifiers() {
        let sql = "SELECT ';' AS \"a;b\"; -- x; y\nSELECT /* ; */ 2;";
        assert_eq!(
            texts(sql, Dialect::Generic),
            ["SELECT ';' AS \"a;b\"", "-- x; y\nSELECT /* ; */ 2"]
        );
    }

    #[test]
    fn comment_only_statements_are_dropped() {
        assert_eq!(
            texts("-- just a note\n;  /* x */ ;", Dialect::Generic),
            Vec::<String>::new()
        );
        assert_eq!(texts("", Dialect::Generic), Vec::<String>::new());
    }

    #[test]
    fn postgres_dollar_quoted_function() {
        let sql =
            "CREATE FUNCTION f() RETURNS int AS $$\n  SELECT 1;\n$$ LANGUAGE sql;\nSELECT f();";
        assert_eq!(
            texts(sql, Dialect::Postgres),
            [
                "CREATE FUNCTION f() RETURNS int AS $$\n  SELECT 1;\n$$ LANGUAGE sql",
                "SELECT f()"
            ]
        );
    }

    #[test]
    fn sqlite_trigger_body() {
        let sql = "CREATE TRIGGER t AFTER INSERT ON a BEGIN\n  UPDATE b SET n = n + 1;\n  \
                   SELECT CASE WHEN 1 THEN 2 END;\nEND;\nSELECT 1;";
        let parts = texts(sql, Dialect::Sqlite);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(parts[0].ends_with("END"));
        assert_eq!(parts[1], "SELECT 1");
    }

    #[test]
    fn mysql_procedure_with_end_if() {
        let sql = "CREATE PROCEDURE p() BEGIN\n  IF 1 THEN SELECT 1; END IF;\n  \
                   WHILE 0 DO SELECT 2; END WHILE;\nEND;\nCALL p();";
        assert_eq!(texts(sql, Dialect::MySql).len(), 2);
    }

    #[test]
    fn mysql_delimiter_command() {
        let sql =
            "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\nCALL p();\n";
        assert_eq!(
            texts(sql, Dialect::MySql),
            ["CREATE PROCEDURE p() BEGIN SELECT 1; END", "CALL p()"]
        );
    }

    #[test]
    fn plain_begin_is_a_transaction_statement() {
        assert_eq!(
            texts("BEGIN; UPDATE t SET a = 1; COMMIT;", Dialect::Postgres),
            ["BEGIN", "UPDATE t SET a = 1", "COMMIT"]
        );
    }

    #[test]
    fn statement_under_cursor() {
        let sql = "SELECT 1;\nSELECT 2;\n\n\nSELECT 3";
        let at = |needle: &str, delta: isize| {
            let offset = (sql.find(needle).unwrap() as isize + delta) as usize;
            statement_at(sql, offset, Dialect::Generic).map(|s| s.text)
        };
        assert_eq!(at("SELECT 2", 3).as_deref(), Some("SELECT 2"));
        // Right after the semicolon: still the statement on that line.
        assert_eq!(at("SELECT 2;", 9).as_deref(), Some("SELECT 2"));
        // On an empty line below: nearest statement above.
        assert_eq!(at("\n\nSELECT 3", 1).as_deref(), Some("SELECT 2"));
        assert_eq!(at("SELECT 3", 8).as_deref(), Some("SELECT 3"));
        assert_eq!(statement_at("", 0, Dialect::Generic), None);
    }

    #[test]
    fn blank_lines_separate_statements_without_semicolons() {
        let sql = "SELECT * FROM a\n\nSELECT * FROM b\nWHERE x = 1\n\n\nUPDATE c SET y = 2";
        let at = |needle: &str| {
            let offset = sql.find(needle).unwrap() + 2;
            statement_at(sql, offset, Dialect::Postgres).map(|s| (s.text, s.range))
        };
        let (text, range) = at("FROM b").unwrap();
        assert_eq!(text, "SELECT * FROM b\nWHERE x = 1");
        assert_eq!(&sql[range], text);
        assert_eq!(at("FROM a").unwrap().0, "SELECT * FROM a");
        assert_eq!(at("UPDATE").unwrap().0, "UPDATE c SET y = 2");
        // Running the whole script still splits only at `;`.
        assert_eq!(split(sql, Dialect::Postgres).len(), 1);
    }

    #[test]
    fn blank_lines_inside_one_statement_are_kept() {
        let cases = [
            // CTE then its main query.
            "WITH x AS (\n  SELECT 1\n)\n\nSELECT * FROM x",
            // Subquery with a blank line inside parentheses.
            "SELECT * FROM t WHERE id IN (\n\nSELECT id FROM u)",
            // Set operation.
            "SELECT 1\nUNION\n\nSELECT 2",
            // Clause after a blank line, not a new statement.
            "SELECT *\nFROM t\n\nWHERE a = 1\n\nORDER BY a",
            // Function body.
            "CREATE FUNCTION f() RETURNS int AS $$\nBEGIN\n\nSELECT 1;\nEND $$ LANGUAGE plpgsql",
        ];
        for sql in cases {
            let s = statement_at(sql, sql.len() - 1, Dialect::Postgres).unwrap();
            assert_eq!(s.text, sql, "{sql:?}");
        }
    }

    #[test]
    fn t_sql_go_lines_end_a_batch() {
        let script =
            "CREATE TABLE a (x int)\nGO\nINSERT INTO a VALUES (1)\ngo 3\nSELECT * FROM a -- GO\n";
        let texts: Vec<_> = split(script, Dialect::SqlServer)
            .into_iter()
            .map(|s| s.text)
            .collect();
        assert_eq!(
            texts,
            [
                "CREATE TABLE a (x int)",
                "INSERT INTO a VALUES (1)",
                "SELECT * FROM a -- GO"
            ]
        );
        // `GO` as a column name or inside a line is not a batch separator.
        let texts: Vec<_> = split("SELECT go FROM t; SELECT 1 AS go", Dialect::SqlServer)
            .into_iter()
            .map(|s| s.text)
            .collect();
        assert_eq!(texts, ["SELECT go FROM t", "SELECT 1 AS go"]);
        // Other dialects know nothing about GO.
        assert_eq!(split("SELECT 1\nGO\nSELECT 2", Dialect::Postgres).len(), 1);
    }
}
