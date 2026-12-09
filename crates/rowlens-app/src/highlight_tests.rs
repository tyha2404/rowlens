//! SQL syntax highlighting as the editor shows it: each token class must get
//! its theme color, in the light and the dark theme, also where the grammar
//! cannot parse a statement.

use std::ops::Range;

use gpui_kit::HighlightStyle;
use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};

const CLASSES: [&str; 7] = [
    "keyword", "string", "number", "comment", "boolean", "type", "function",
];

fn styles(sql: &str, theme: &HighlightTheme) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut hl = SyntaxHighlighter::new("sql");
    crate::completion::highlight_sql_with(&mut hl, sql.to_owned(), theme).1
}

/// `token:class` for each occurrence of `token` in `sql` outside quotes,
/// where the class is read from the color at the token's start.
fn classes_of(
    sql: &str,
    styles: &[(Range<usize>, HighlightStyle)],
    theme: &HighlightTheme,
    token: &str,
) -> Vec<String> {
    let bytes = sql.as_bytes();
    let word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = sql[from..].find(token) {
        let at = from + i;
        from = at + token.len();
        let edges = !word(at.checked_sub(1).and_then(|j| bytes.get(j))) && !word(bytes.get(from));
        let quotes = sql[..at].matches(['\'', '"', '`']).count();
        if !edges || quotes % 2 == 1 {
            continue;
        }
        let color = styles
            .iter()
            .find(|(r, _)| r.start <= at && at < r.end)
            .and_then(|(_, s)| s.color);
        let class = CLASSES
            .iter()
            .find(|c| color.is_some() && theme.style(c).and_then(|t| t.color) == color)
            .map_or("plain", |c| c);
        out.push(format!("{token}:{class}"));
    }
    assert!(!out.is_empty(), "{token} not in the text");
    out
}

fn assert_classes(sql: &str, expected: &[(&str, &str)]) {
    for theme in [
        HighlightTheme::default_light(),
        HighlightTheme::default_dark(),
    ] {
        let styles = styles(sql, &theme);
        let mut wrong = Vec::new();
        for (token, class) in expected {
            for got in classes_of(sql, &styles, &theme, token) {
                if got != format!("{token}:{class}") {
                    wrong.push(format!("{got} (want {class})"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}: {wrong:?}", theme.name);
    }
}

#[test]
fn partition_statements() {
    let sql = "\
SELECT * FROM `rowlens`.`sales` PARTITION (`p2024`) LIMIT 500;
CREATE TABLE \"pt\".\"events_2025\" PARTITION OF \"pt\".\"events\" FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
CREATE TABLE \"pt\".\"events_default\" PARTITION OF \"pt\".\"events\" DEFAULT;
CREATE TABLE \"pt\".\"logs_0\" PARTITION OF \"pt\".\"logs\" FOR VALUES WITH (MODULUS 2, REMAINDER 0);";
    assert_classes(
        sql,
        &[
            ("SELECT", "keyword"),
            ("FROM", "keyword"),
            ("PARTITION", "keyword"),
            ("LIMIT", "keyword"),
            ("500", "number"),
            ("CREATE", "keyword"),
            ("TABLE", "keyword"),
            ("OF", "keyword"),
            ("FOR", "keyword"),
            ("VALUES", "keyword"),
            ("TO", "keyword"),
            ("'2025-01-01'", "string"),
            ("'2026-01-01'", "string"),
            ("DEFAULT", "keyword"),
            ("WITH", "keyword"),
            ("MODULUS", "keyword"),
            ("REMAINDER", "keyword"),
            ("2", "number"),
            ("0", "number"),
        ],
    );
}

/// Code after a statement the grammar cannot parse keeps its colors, on the
/// same line and below.
#[test]
fn after_an_unparsed_statement() {
    let sql = "\
CREATE TABLE p_0 PARTITION OF p FOR VALUES WITH (MODULUS 2, REMAINDER 0); SELECT 'it''s', 42, 3.14, TRUE, NULL FROM t WHERE a IS NOT NULL; -- done
/* block */ SELECT CASE WHEN x > 1 THEN 'big' ELSE 'small' END FROM t ORDER BY x DESC;";
    assert_classes(
        sql,
        &[
            ("CREATE", "keyword"),
            ("PARTITION", "keyword"),
            ("MODULUS", "keyword"),
            ("REMAINDER", "keyword"),
            ("SELECT", "keyword"),
            ("'it''s'", "string"),
            ("42", "number"),
            ("3.14", "number"),
            ("TRUE", "boolean"),
            ("NULL", "keyword"),
            ("NOT", "keyword"),
            ("WHERE", "keyword"),
            ("-- done", "comment"),
            ("/* block */", "comment"),
            ("CASE", "keyword"),
            ("WHEN", "keyword"),
            ("THEN", "keyword"),
            ("ELSE", "keyword"),
            ("END", "keyword"),
            ("'big'", "string"),
            ("ORDER", "keyword"),
            ("DESC", "keyword"),
        ],
    );
}

/// Every class the grammar knows gets its color, the same everywhere.
#[test]
fn token_classes() {
    let sql = "\
-- comment
WITH r AS (SELECT o.id FROM orders o WHERE o.total > 10.5 AND o.status IN ('paid'))
SELECT COUNT(*) AS n, CASE WHEN n > 1 THEN 'big' ELSE 'small' END FROM r
ORDER BY n DESC NULLS LAST LIMIT 20;
CREATE TEMPORARY TABLE x (a TEXT NOT NULL DEFAULT 'z', b INT UNIQUE, c BOOLEAN DEFAULT FALSE);";
    assert_classes(
        sql,
        &[
            ("-- comment", "comment"),
            ("WITH", "keyword"),
            ("10.5", "number"),
            ("20", "number"),
            ("'paid'", "string"),
            ("CASE", "keyword"),
            ("WHEN", "keyword"),
            ("THEN", "keyword"),
            ("ELSE", "keyword"),
            ("DESC", "keyword"),
            ("NULLS", "keyword"),
            ("LAST", "keyword"),
            ("TEMPORARY", "keyword"),
            ("NULL", "keyword"),
            ("DEFAULT", "keyword"),
            ("UNIQUE", "keyword"),
            ("FALSE", "boolean"),
        ],
    );
}

/// Keywords, strings, numbers, comments and booleans are told apart by color.
#[test]
fn classes_have_distinct_colors() {
    for theme in [
        HighlightTheme::default_light(),
        HighlightTheme::default_dark(),
    ] {
        let colors: Vec<_> = ["keyword", "string", "number", "comment", "boolean"]
            .iter()
            .map(|c| theme.style(c).and_then(|s| s.color))
            .collect();
        for (i, color) in colors.iter().enumerate() {
            assert!(color.is_some());
            assert!(
                !colors[i + 1..].contains(color),
                "{}: shared color",
                theme.name
            );
        }
    }
}

/// The editor styles only the visible rows: an error region that starts
/// above them is still read correctly from its start.
#[test]
fn visible_range_inside_an_unparsed_statement() {
    let sql = "\
CREATE TABLE p_0 PARTITION OF p
  FOR VALUES WITH (MODULUS 2, REMAINDER 0);
SELECT 'a', 7 FROM t; -- c";
    let visible = sql.find("  FOR").unwrap()..sql.len();
    for theme in [
        HighlightTheme::default_light(),
        HighlightTheme::default_dark(),
    ] {
        let mut hl = SyntaxHighlighter::new("sql");
        hl.update(None, &gpui_kit::component::input::Rope::from(sql), None);
        let styles: Vec<_> = hl.styles(&visible, &*theme);
        for (token, class) in [
            ("FOR", "keyword"),
            ("MODULUS", "keyword"),
            ("2", "number"),
            ("'a'", "string"),
            ("7", "number"),
            ("-- c", "comment"),
        ] {
            assert_eq!(
                classes_of(sql, &styles, &theme, token),
                vec![format!("{token}:{class}")],
                "{}",
                theme.name
            );
        }
    }
}
