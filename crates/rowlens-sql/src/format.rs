//! Configurable SQL formatter that preserves comments and token semantics.
//!
//! The formatter only ever changes the whitespace *between* tokens and the
//! case of keywords. Tokens that touch in the input (`>=`, `->>`, `::`,
//! `E'..'`, `@x`, `$1`, `:name`, ...) keep touching in the output, so
//! multi-character operators and prefixed literals are never split. Strings,
//! quoted identifiers, comments and identifiers are copied verbatim.

use crate::{Dialect, Lexer, Token, TokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordCase {
    Upper,
    Lower,
    Preserve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommaStyle {
    Trailing,
    Leading,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatOptions {
    pub keyword_case: KeywordCase,
    pub indent: String,
    pub comma_style: CommaStyle,
    pub newline_before_clause: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            keyword_case: KeywordCase::Upper,
            indent: "    ".to_string(),
            comma_style: CommaStyle::Trailing,
            newline_before_clause: true,
        }
    }
}

/// What goes between two emitted tokens.
enum Sep {
    None,
    Space,
    /// Line break followed by this many indent units.
    Newline(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    /// The statement itself.
    Stmt,
    /// A parenthesised subquery: its clauses go on their own lines.
    Sub,
    /// A parenthesised list that is broken one item per line
    /// (`CREATE TABLE t ( … )`).
    List,
}

/// A statement or a parenthesised block being laid out.
struct Block {
    kind: BlockKind,
    /// Indent level of the clauses (or items) of this block.
    base: usize,
    /// Open `(` of the plain kind (function calls, `IN (1, 2)`) inside it.
    plain: usize,
    /// Inside `WHERE` / `HAVING`: `AND` / `OR` start a new line.
    cond: bool,
    /// Before the main statement of a `WITH`: commas separate the CTEs.
    cte: bool,
}

impl Block {
    fn new(kind: BlockKind, base: usize) -> Self {
        Self {
            kind,
            base,
            plain: 0,
            cond: false,
            cte: false,
        }
    }
}

pub fn format_sql(sql: &str, dialect: Dialect, opts: &FormatOptions) -> String {
    let tokens: Vec<Token> = Lexer::new(sql, dialect)
        .filter(|t| t.kind != TokenKind::Whitespace)
        .collect();
    let mut out = String::with_capacity(sql.len() + 64);
    let mut blocks = vec![Block::new(BlockKind::Stmt, 0)];
    // Last emitted token (comments included).
    let mut prev: Option<usize> = None;
    // A line comment or `;` was emitted: the next token starts a new line.
    let mut pending_newline = false;
    // A `;` ended a statement: a blank line separates it from the next one.
    let mut after_statement = false;
    // The next code token goes on a new line at this indent level (the first
    // item of a `SELECT` list, the first statement of a subquery…).
    let mut next_break: Option<usize> = None;
    // Whether the current statement has emitted any code token yet.
    let mut stmt_started = false;
    // First word of the current statement, upper-cased.
    let mut stmt_first = String::new();
    // Indent level of the line being written.
    let mut line_level: usize = 0;
    // Line level of each open `CASE`.
    let mut cases: Vec<usize> = Vec::new();
    let mut between = false;
    let leading_commas = opts.comma_style == CommaStyle::Leading;
    let breaks = opts.newline_before_clause;

    for (i, tok) in tokens.iter().enumerate() {
        let text = tok.text(sql);
        let upper = text.to_ascii_uppercase();
        let is_comment = tok.kind == TokenKind::Comment;
        let is_punct = |s: &str| tok.kind == TokenKind::Punct && text == s;
        let is_kw = tok.kind == TokenKind::Word && !is_identifier_position(sql, &tokens, i);
        let prev_is_open =
            prev.is_some_and(|p| tokens[p].kind == TokenKind::Punct && tokens[p].text(sql) == "(");

        // ---- closing paren: which kind of paren is it? -------------------
        let mut closes_block: Option<usize> = None;
        if is_punct(")") {
            let top = blocks.last_mut().expect("statement block");
            if top.plain > 0 {
                top.plain -= 1;
            } else if blocks.len() > 1 {
                let b = blocks.pop().expect("block");
                closes_block = Some(b.base.saturating_sub(1));
            }
        }
        let top = blocks.last().expect("statement block");
        let in_stmt_level = top.plain == 0 && top.kind != BlockKind::List;

        let clause = !is_comment
            && breaks
            && in_stmt_level
            && starts_clause(sql, &tokens, i)
            && !(is_punct("(") || is_punct(")"));
        let is_join = clause && is_join_clause(&upper);
        let clause_level = if is_join { top.base + 1 } else { top.base };
        // Indent of a fresh line before this token.
        let line_indent = if let Some(level) = closes_block {
            level
        } else if clause {
            clause_level
        } else if !stmt_started {
            top.base
        } else {
            top.base + 1
        };

        // AND / OR of a WHERE or HAVING, CASE arms.
        let mut forced: Option<usize> = None;
        if is_kw && breaks {
            match upper.as_str() {
                "BETWEEN" => between = true,
                "AND" if between => between = false,
                "AND" | "OR" if top.cond && top.plain == 0 => forced = Some(top.base + 1),
                "WHEN" | "ELSE" if !cases.is_empty() => {
                    forced = cases.last().map(|l| l + 1);
                }
                "END" if !cases.is_empty() => forced = cases.last().copied(),
                _ => {}
            }
        }

        let sep = match prev {
            None => Sep::None,
            Some(_) if pending_newline => Sep::Newline(line_indent),
            Some(p) => {
                let p_tok = &tokens[p];
                let gap = &sql[p_tok.range.end..tok.range.start];
                let p_text = p_tok.text(sql);
                let p_punct = |s: &str| p_tok.kind == TokenKind::Punct && p_text == s;
                if is_comment {
                    // Keep a comment on its own line if it was on its own line.
                    if gap.contains('\n') {
                        Sep::Newline(line_indent)
                    } else {
                        Sep::Space
                    }
                } else if p_tok.kind == TokenKind::Comment {
                    Sep::Space
                } else if let Some(level) = closes_block {
                    // `)` of a subquery / column list: on its own line, unless empty.
                    if prev_is_open {
                        Sep::None
                    } else {
                        Sep::Newline(level)
                    }
                } else if let Some(level) = next_break {
                    Sep::Newline(level)
                } else if is_punct(",") {
                    if leading_commas && top.plain == 0 && top.kind != BlockKind::List {
                        Sep::Newline(top.base + 1)
                    } else {
                        Sep::None
                    }
                } else if is_punct(")") || is_punct(";") || p_punct("(") {
                    Sep::None
                } else if p_punct(",") {
                    if !leading_commas && breaks && top.plain == 0 {
                        Sep::Newline(match top.kind {
                            BlockKind::List => top.base,
                            _ if top.cte => top.base,
                            _ => top.base + 1,
                        })
                    } else {
                        Sep::Space
                    }
                } else if let Some(level) = forced {
                    Sep::Newline(level)
                } else if clause && (!gap.is_empty() || p_punct(")")) {
                    Sep::Newline(clause_level)
                } else if gap.is_empty() {
                    // Touching tokens stay touching: `>=`, `::`, `E'x'`, `@v`, `$1`.
                    Sep::None
                } else {
                    Sep::Space
                }
            }
        };
        if !is_comment {
            next_break = None;
        }

        match sep {
            Sep::None => {}
            Sep::Space => out.push(' '),
            Sep::Newline(level) => {
                out.push('\n');
                if after_statement {
                    out.push('\n');
                }
                for _ in 0..level {
                    out.push_str(&opts.indent);
                }
                line_level = level;
            }
        }

        if is_kw && is_keyword(text) {
            match opts.keyword_case {
                KeywordCase::Upper => out.push_str(&upper),
                KeywordCase::Lower => out.push_str(&text.to_ascii_lowercase()),
                KeywordCase::Preserve => out.push_str(text),
            }
        } else {
            out.push_str(text);
        }

        // ---- state after the token ----------------------------------------
        pending_newline = false;
        after_statement = false;
        if is_comment {
            pending_newline = text.starts_with("--") || text.starts_with('#');
        } else if is_punct(";") {
            pending_newline = true;
            after_statement = true;
            stmt_started = false;
            stmt_first.clear();
            blocks.truncate(1);
            blocks[0] = Block::new(BlockKind::Stmt, 0);
            cases.clear();
            between = false;
            line_level = 0;
        } else {
            if !stmt_started {
                stmt_first = upper.clone();
                if is_kw && upper == "WITH" {
                    blocks[0].cte = true;
                }
            }
            stmt_started = true;
            if is_punct("(") {
                let next = next_code(&tokens, i);
                let next_word = word_at(sql, &tokens, next);
                let top = blocks.last_mut().expect("statement block");
                let sub = breaks && matches!(next_word.as_deref(), Some("SELECT" | "WITH"));
                let list = breaks
                    && top.kind == BlockKind::Stmt
                    && top.plain == 0
                    && stmt_first == "CREATE"
                    && prev.is_some_and(|p| tokens[p].kind == TokenKind::Word)
                    && next.is_some();
                if sub || list {
                    let base = line_level + 1;
                    blocks.push(Block::new(
                        if sub { BlockKind::Sub } else { BlockKind::List },
                        base,
                    ));
                    next_break = Some(base);
                } else {
                    top.plain += 1;
                }
            } else if clause {
                let top = blocks.last_mut().expect("statement block");
                top.cond = matches!(upper.as_str(), "WHERE" | "HAVING");
                if top.cte && matches!(upper.as_str(), "SELECT" | "INSERT" | "UPDATE" | "DELETE") {
                    top.cte = false;
                }
                let lists = match upper.as_str() {
                    "SELECT" | "VALUES" => true,
                    "SET" => stmt_first == "UPDATE",
                    _ => false,
                };
                // A single item (`SELECT 1`, `SELECT *`) stays on the keyword's line.
                if lists && list_has_comma(sql, &tokens, i) {
                    next_break = Some(top.base + 1);
                }
            } else if is_kw
                && matches!(upper.as_str(), "DISTINCT" | "ALL")
                && prev.is_some_and(|p| word_at(sql, &tokens, Some(p)).as_deref() == Some("SELECT"))
            {
                // `SELECT DISTINCT`: the list still starts on the next line.
                if list_has_comma(sql, &tokens, i) {
                    next_break = Some(blocks.last().map_or(1, |b| b.base + 1));
                }
            } else if is_kw && upper == "CASE" {
                cases.push(line_level);
            } else if is_kw && upper == "END" && !cases.is_empty() {
                cases.pop();
            }
        }
        prev = Some(i);
    }

    out
}

/// Whether the list that follows token `i` (up to the next clause, `;` or the
/// closing paren of the block) has more than one item.
fn list_has_comma(sql: &str, tokens: &[Token], i: usize) -> bool {
    let mut depth = 0usize;
    for j in i + 1..tokens.len() {
        let t = &tokens[j];
        if t.kind == TokenKind::Punct {
            match t.text(sql) {
                "(" => depth += 1,
                ")" if depth == 0 => return false,
                ")" => depth -= 1,
                ";" => return false,
                "," if depth == 0 => return true,
                _ => {}
            }
        } else if depth == 0 && starts_clause(sql, tokens, j) {
            return false;
        }
    }
    false
}

/// Whether `upper` (a clause keyword) starts a join: those lines are indented
/// under `FROM`.
fn is_join_clause(upper: &str) -> bool {
    matches!(
        upper,
        "JOIN" | "INNER" | "LEFT" | "RIGHT" | "FULL" | "CROSS" | "NATURAL"
    )
}

/// Index of the nearest non-comment token before `i`.
fn prev_code(tokens: &[Token], i: usize) -> Option<usize> {
    tokens[..i]
        .iter()
        .rposition(|t| t.kind != TokenKind::Comment)
}

/// Index of the nearest non-comment token after `i`.
fn next_code(tokens: &[Token], i: usize) -> Option<usize> {
    tokens[i + 1..]
        .iter()
        .position(|t| t.kind != TokenKind::Comment)
        .map(|j| i + 1 + j)
}

fn is_punct_at(sql: &str, tokens: &[Token], i: Option<usize>, s: &str) -> bool {
    i.is_some_and(|i| tokens[i].kind == TokenKind::Punct && tokens[i].text(sql) == s)
}

fn word_at(sql: &str, tokens: &[Token], i: Option<usize>) -> Option<String> {
    i.filter(|&i| tokens[i].kind == TokenKind::Word)
        .map(|i| tokens[i].text(sql).to_ascii_uppercase())
}

/// Whether the word at `i` is used as a name although it is spelled like a
/// keyword (`t.end`, `view.id`, `FROM view`, `AS end`), so its case is kept.
fn is_identifier_position(sql: &str, tokens: &[Token], i: usize) -> bool {
    let prev = prev_code(tokens, i);
    if is_punct_at(sql, tokens, prev, ".") || is_punct_at(sql, tokens, next_code(tokens, i), ".") {
        return true;
    }
    let upper = tokens[i].text(sql).to_ascii_uppercase();
    let always_keyword = matches!(
        upper.as_str(),
        "SELECT" | "SET" | "NULL" | "TRUE" | "FALSE" | "NOT" | "EXISTS" | "VALUES" | "WITH"
    );
    !always_keyword
        && word_at(sql, tokens, prev).is_some_and(|w| {
            matches!(
                w.as_str(),
                "FROM" | "JOIN" | "INTO" | "UPDATE" | "TABLE" | "AS"
            )
        })
}

/// Whether the keyword at `i` begins a clause that goes on a new line.
fn starts_clause(sql: &str, tokens: &[Token], i: usize) -> bool {
    let tok = &tokens[i];
    if tok.kind != TokenKind::Word || is_identifier_position(sql, tokens, i) {
        return false;
    }
    let upper = tok.text(sql).to_ascii_uppercase();
    if !is_major_clause(&upper) {
        return false;
    }
    let prev = prev_code(tokens, i);
    let prev_word = word_at(sql, tokens, prev);
    let next_is_paren = is_punct_at(sql, tokens, next_code(tokens, i), "(");
    match upper.as_str() {
        // `LEFT JOIN`: the break goes before LEFT, not before JOIN.
        "JOIN" => !prev_word.is_some_and(|w| {
            matches!(
                w.as_str(),
                "LEFT" | "RIGHT" | "FULL" | "INNER" | "CROSS" | "OUTER" | "NATURAL"
            )
        }),
        // `left(name, 3)` is a function call.
        "LEFT" | "RIGHT" => !next_is_paren,
        // `IS DISTINCT FROM`, `DELETE FROM`
        "FROM" => !matches!(prev_word.as_deref(), Some("DISTINCT" | "DELETE")),
        // MySQL `ON DUPLICATE KEY UPDATE c = VALUES(c)`.
        "VALUES" => {
            !(prev.is_some_and(|p| tokens[p].kind == TokenKind::Punct)
                && !is_punct_at(sql, tokens, prev, ")"))
        }
        _ => true,
    }
}

fn is_major_clause(upper: &str) -> bool {
    matches!(
        upper,
        "SELECT"
            | "FROM"
            | "WHERE"
            | "GROUP"
            | "HAVING"
            | "ORDER"
            | "LIMIT"
            | "OFFSET"
            | "UNION"
            | "INTERSECT"
            | "EXCEPT"
            | "JOIN"
            | "INNER"
            | "LEFT"
            | "RIGHT"
            | "FULL"
            | "CROSS"
            | "NATURAL"
            | "SET"
            | "VALUES"
            | "RETURNING"
    )
}

fn is_keyword(word: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "SELECT",
        "FROM",
        "WHERE",
        "AND",
        "OR",
        "NOT",
        "IN",
        "IS",
        "NULL",
        "TRUE",
        "FALSE",
        "AS",
        "ON",
        "USING",
        "JOIN",
        "INNER",
        "LEFT",
        "RIGHT",
        "FULL",
        "OUTER",
        "CROSS",
        "NATURAL",
        "GROUP",
        "BY",
        "HAVING",
        "ORDER",
        "ASC",
        "DESC",
        "LIMIT",
        "OFFSET",
        "DISTINCT",
        "ALL",
        "CASE",
        "WHEN",
        "THEN",
        "ELSE",
        "END",
        "LIKE",
        "ILIKE",
        "BETWEEN",
        "EXISTS",
        "CAST",
        "WITH",
        "RECURSIVE",
        "INSERT",
        "INTO",
        "VALUES",
        "UPDATE",
        "SET",
        "DELETE",
        "RETURNING",
        "UNION",
        "INTERSECT",
        "EXCEPT",
        "CREATE",
        "TABLE",
        "ALTER",
        "DROP",
        "INDEX",
        "VIEW",
    ];
    KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIALECTS: [Dialect; 4] = [
        Dialect::Generic,
        Dialect::Postgres,
        Dialect::MySql,
        Dialect::Sqlite,
    ];

    fn non_ws_tokens(sql: &str, dialect: Dialect) -> Vec<String> {
        Lexer::new(sql, dialect)
            .filter(|t| t.kind != TokenKind::Whitespace)
            .map(|t| t.text(sql).to_ascii_lowercase())
            .collect()
    }

    /// Lexical units as the database sees them: runs of touching tokens
    /// (so `>=` is one unit and `> =` two), with `( ) , ;` and comments as
    /// units of their own. Keyword case is ignored; everything else,
    /// including comment and string content, must match exactly.
    fn units(sql: &str, dialect: Dialect) -> Vec<String> {
        let mut units = Vec::new();
        let mut cur = String::new();
        for t in Lexer::new(sql, dialect) {
            let text = t.text(sql);
            match t.kind {
                TokenKind::Whitespace => {
                    units.extend((!cur.is_empty()).then(|| std::mem::take(&mut cur)))
                }
                TokenKind::Comment => {
                    units.extend((!cur.is_empty()).then(|| std::mem::take(&mut cur)));
                    units.push(text.to_string());
                }
                TokenKind::Punct if matches!(text, "(" | ")" | "," | ";") => {
                    units.extend((!cur.is_empty()).then(|| std::mem::take(&mut cur)));
                    units.push(text.to_string());
                }
                TokenKind::Word if is_keyword(text) => cur.push_str(&text.to_ascii_lowercase()),
                _ => cur.push_str(text),
            }
        }
        units.extend((!cur.is_empty()).then_some(cur));
        units
    }

    fn fmt(sql: &str, d: Dialect) -> String {
        format_sql(sql, d, &FormatOptions::default())
    }

    const CORPUS: &[&str] = &[
        "select id, name from users where active = true order by name;",
        "select u.id, count(o.id) from users u left join orders o on o.user_id = u.id group by u.id having count(o.id) > 1;",
        "insert into logs (level, message) values ('info', 'started');",
        "update users set active = false where last_login < '2024-01-01';",
        "delete from sessions where expires_at < now();",
        "with recent as (select * from orders where total > 100) select * from recent;",
        "select /* comment */ id, -- line comment\n name from users;",
        "select a + b as sum_ab, coalesce(c, 0) from t where x in (1, 2, 3);",
        "select case when x > 0 then 'pos' else 'neg' end from nums;",
        "select * from public.users where id = :id;",
        "SELECT a FROM t WHERE a <> b AND c >= d AND e != f AND g || h = 'x' AND i<=j",
        "SELECT E'a\\nb', e'it\\'s', N'x', x'ff', B'01'",
        "SELECT data->>'k', data->'k', data#>>'{a,b}', x::int, y :: text FROM t",
        "SELECT 1e-5, -1, a-1, a - -1, a*-1, 1.5, .5",
        "SELECT @x := 1, @@session.sql_mode, @`q`",
        "SELECT * FROM view WHERE a <=> b LIMIT 1, 2",
        "SELECT a FROM t # c\nWHERE b = 'x\\'y'",
        "SELECT a, -- first\n b FROM t",
        "SELECT 1 FROM t WHERE a = -1",
        "SELECT $1, $2::int, $$dollar ' \" $$, $tag$x$tag$ FROM t WHERE a = ANY($3)",
        "SELECT f(a => 1, b := 2), arr[1], arr[1:2] FROM t",
        "SELECT view.index, t.end, x AS end FROM view JOIN t ON t.left = view.id",
        "SELECT left(name, 3), right(name, 2) FROM t LEFT OUTER JOIN u USING (id) NATURAL JOIN v",
        "SELECT * FROM a CROSS JOIN b FULL JOIN c ON c.x=b.x RIGHT JOIN d ON true",
        "SELECT a IS DISTINCT FROM b, c IS NOT DISTINCT FROM NULL FROM t",
        "INSERT INTO t (a) VALUES (1) ON DUPLICATE KEY UPDATE a = VALUES(a), b=VALUES (b)",
        "INSERT INTO t (a) VALUES (1) ON CONFLICT (a) DO UPDATE SET a = excluded.a RETURNING *",
        "SELECT `a`, \"b\", 'c', [d] FROM `t``x` WHERE \"q\"\"x\" = 'it''s'",
        "SELECT 'unterminated   ",
        "SELECT 1 /* unterminated   ",
        "SELECT 1 /* a /* nested */ b */ , 2",
        "SELECT a FROM t -- trailing   ",
        "SELECT\r\n a -- crlf\r\n FROM t\r\n",
        "SELECT * FROM t WHERE a IN(1,2) AND EXISTS(SELECT 1) OR NOT(a)",
        "SELECT a FROM t UNION ALL SELECT b FROM u EXCEPT SELECT c FROM v INTERSECT SELECT d FROM w",
        "CREATE TABLE t (id int primary key, name text not null default 'x'); DROP TABLE t;",
        "SELECT é.ü, 'ß' FROM \"日本\" é WHERE é.ü = 'ü'",
        "SELECT a.b.c, a . b, (a), ( b ), f( x ), f ( y ) FROM t",
        "SELECT x FROM t WHERE a !~ 'x' AND b ~* 'y' AND c && d AND e @> f AND g <@ h",
        "SELECT a,b,c FROM t;;SELECT 1",
        "  \n\t ",
        "",
        "-- only a comment",
        "/* c1 */ /* c2 */ SELECT 1",
        "SELECT 1 FROM t WHERE x = 1 -- c\n-- d\nAND y = 2",
        "select a from(select 1 as a)x where(a)=1",
        "select 'a'from t",
        "SELECT DISTINCT ON (a) a, b FROM t ORDER BY a, b DESC NULLS LAST LIMIT 10 OFFSET 5",
        "UPDATE t SET a = 1, b = 2 WHERE c = 3",
        "SELECT a FROM t FOR UPDATE",
    ];

    fn option_variants() -> Vec<FormatOptions> {
        let base = FormatOptions::default();
        vec![
            base.clone(),
            FormatOptions {
                keyword_case: KeywordCase::Lower,
                comma_style: CommaStyle::Leading,
                ..base.clone()
            },
            FormatOptions {
                keyword_case: KeywordCase::Preserve,
                indent: "\t".into(),
                newline_before_clause: false,
                ..base.clone()
            },
            FormatOptions {
                comma_style: CommaStyle::Leading,
                newline_before_clause: false,
                ..base
            },
        ]
    }

    #[test]
    fn formats_200_statements_preserving_tokens() {
        for i in 0..200 {
            let sql = CORPUS[i % 10];
            let formatted = format_sql(sql, Dialect::Postgres, &FormatOptions::default());
            assert_eq!(
                non_ws_tokens(sql, Dialect::Postgres),
                non_ws_tokens(&formatted, Dialect::Postgres),
                "Token mismatch on sample {i}: {sql} -> {formatted}"
            );
        }
    }

    /// Property: for every corpus entry, every prefix of it (half-typed SQL),
    /// every dialect and option set, formatting keeps the lexical units and
    /// is idempotent.
    #[test]
    fn format_is_token_preserving_and_idempotent() {
        let variants = option_variants();
        let mut checked = 0;
        for sql in CORPUS {
            let ends = sql.char_indices().map(|(i, _)| i).chain([sql.len()]);
            for end in ends {
                let input = &sql[..end];
                for d in DIALECTS {
                    for opts in &variants {
                        let once = format_sql(input, d, opts);
                        assert_eq!(
                            units(input, d),
                            units(&once, d),
                            "units changed ({d:?}, {opts:?}):\n{input:?}\n-> {once:?}"
                        );
                        let twice = format_sql(&once, d, opts);
                        assert_eq!(once, twice, "not idempotent ({d:?}, {opts:?}): {input:?}");
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 10_000);
    }

    #[test]
    fn regress_multi_char_operators_kept_together() {
        let pg = Dialect::Postgres;
        for (sql, needle) in [
            ("select * from t where a >= 1", "a >= 1"),
            ("select * from t where a <= 1", "a <= 1"),
            ("select * from t where a <> 1", "a <> 1"),
            ("select * from t where a != 1", "a != 1"),
            ("select data->>'k' from t", "data->>'k'"),
            ("select data->'k' from t", "data->'k'"),
            ("select x::text from t", "x::text"),
            ("select a || b from t", "a || b"),
            ("select f(a => 1)", "a => 1"),
            ("select E'a\\nb'", "E'a\\nb'"),
            ("select * from t where id = $1", "$1"),
            ("select * from t where id = :name", ":name"),
        ] {
            let out = fmt(sql, pg);
            assert!(out.contains(needle), "{sql:?} -> {out:?}");
        }
        for (sql, needle) in [
            ("select @x := 1", "@x := 1"),
            ("select @@session.sql_mode", "@@session.sql_mode"),
            ("select * from t where a <=> b", "a <=> b"),
        ] {
            let out = fmt(sql, Dialect::MySql);
            assert!(out.contains(needle), "{sql:?} -> {out:?}");
        }
    }

    #[test]
    fn regress_identifiers_keep_their_case() {
        let out = fmt(
            "select view.index, t.end from view join t on t.left = view.id",
            Dialect::Postgres,
        );
        assert!(out.contains("view.index"), "{out}");
        assert!(out.contains("t.end"), "{out}");
        assert!(out.contains("FROM view"), "{out}");
        assert!(out.contains("t.left"), "{out}");
        let out = fmt("select x as end from t", Dialect::Postgres);
        assert!(out.contains("AS end"), "{out}");
        let out = fmt(
            "select MyCol, \"Quoted\", 'Str' from MyTable",
            Dialect::Postgres,
        );
        assert_eq!(
            out,
            "SELECT\n    MyCol,\n    \"Quoted\",\n    'Str'\nFROM MyTable"
        );
        let out = fmt("SELECT a FROM t", Dialect::Postgres);
        let lower = format_sql(
            "SELECT A FROM T",
            Dialect::Postgres,
            &FormatOptions {
                keyword_case: KeywordCase::Lower,
                ..FormatOptions::default()
            },
        );
        assert_eq!(out, "SELECT a\nFROM t");
        assert_eq!(lower, "select A\nfrom T");
    }

    #[test]
    fn regress_unterminated_string_keeps_trailing_spaces() {
        assert_eq!(fmt("select 'abc   ", Dialect::Postgres), "SELECT 'abc   ");
        assert_eq!(
            fmt("select 1 /* note   ", Dialect::Postgres),
            "SELECT 1 /* note   "
        );
        assert_eq!(fmt("select 1 -- c  ", Dialect::Postgres), "SELECT 1 -- c  ");
    }

    #[test]
    fn regress_no_double_spaces_in_parens() {
        let out = fmt(
            "insert into s.t (a, \"b\") values (1, 2)",
            Dialect::Postgres,
        );
        assert!(!out.contains("  \""), "{out:?}");
        assert!(out.contains("(a, \"b\")"), "{out:?}");
        assert_eq!(fmt("select f( a ,b )", Dialect::Postgres), "SELECT f(a, b)");
    }

    #[test]
    fn layout() {
        assert_eq!(
            fmt(
                "select u.id, count(*) from users u left join orders o on o.uid = u.id where u.id > 1 and o.total between 1 and 5 or u.x is null group by u.id order by 2 desc limit 5",
                Dialect::Postgres
            ),
            "SELECT\n    u.id,\n    count(*)\nFROM users u\n    LEFT JOIN orders o ON o.uid = u.id\nWHERE u.id > 1\n    AND o.total BETWEEN 1 AND 5\n    OR u.x IS NULL\nGROUP BY u.id\nORDER BY 2 DESC\nLIMIT 5"
        );
        assert_eq!(
            fmt("select a, -- first\n b from t; select 2", Dialect::Postgres),
            "SELECT\n    a, -- first\n    b\nFROM t;\n\nSELECT 2"
        );
        let leading = FormatOptions {
            comma_style: CommaStyle::Leading,
            ..FormatOptions::default()
        };
        assert_eq!(
            format_sql("select a, b from t", Dialect::Postgres, &leading),
            "SELECT\n    a\n    , b\nFROM t"
        );
    }

    #[test]
    fn single_item_lists_stay_on_the_keyword_line() {
        assert_eq!(fmt("select 1", Dialect::Postgres), "SELECT 1");
        assert_eq!(
            fmt("select * from t", Dialect::Postgres),
            "SELECT *\nFROM t"
        );
    }

    #[test]
    fn subqueries_case_and_ctes_are_indented() {
        assert_eq!(
            fmt(
                "select id, (select max(total) from orders o where o.uid = u.id) as m, case when a > 1 then 'x' else 'z' end as c from users u where id in (select uid from t)",
                Dialect::Postgres
            ),
            "SELECT\n    id,\n    (\n        SELECT max(total)\n        FROM orders o\n        WHERE o.uid = u.id\n    ) AS m,\n    CASE\n        WHEN a > 1 THEN 'x'\n        ELSE 'z'\n    END AS c\nFROM users u\nWHERE id IN (\n    SELECT uid\n    FROM t\n)"
        );
        assert_eq!(
            fmt(
                "with a as (select 1 as x, 2 as y), b as (select 2) select * from a join b on a.x = b.x",
                Dialect::Postgres
            ),
            "WITH a AS (\n    SELECT\n        1 AS x,\n        2 AS y\n),\nb AS (\n    SELECT 2\n)\nSELECT *\nFROM a\n    JOIN b ON a.x = b.x"
        );
    }

    #[test]
    fn dml_and_ddl_lists_go_one_per_line() {
        assert_eq!(
            fmt(
                "create table t (id int primary key, name varchar(20) not null, price numeric(12,2))",
                Dialect::Postgres
            ),
            "CREATE TABLE t (\n    id int primary key,\n    name varchar(20) NOT NULL,\n    price numeric(12, 2)\n)"
        );
        assert_eq!(
            fmt(
                "insert into t (a, b) values (1, 2), (3, 4)",
                Dialect::Postgres
            ),
            "INSERT INTO t (a, b)\nVALUES\n    (1, 2),\n    (3, 4)"
        );
        assert_eq!(
            fmt(
                "update t set a = 1, b = 2 where c = 3 and d = 4",
                Dialect::Postgres
            ),
            "UPDATE t\nSET\n    a = 1,\n    b = 2\nWHERE c = 3\n    AND d = 4"
        );
    }
}
