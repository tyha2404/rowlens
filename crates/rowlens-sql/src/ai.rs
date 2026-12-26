//! S18 — AI Assistant helpers: schema-only context builder (never includes row data)
//! and safety validation of generated SQL using S9 parser + analyzer.

use std::collections::HashMap;

use crate::parser::{ParsedStatement, parse_statement};
use crate::{Analysis, Catalog, Dialect, Lexer, StatementKind, Token, TokenKind, analyze, split};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiSqlValidation {
    pub analysis: Analysis,
    pub syntax_errors: Vec<String>,
    pub is_safe_to_preview: bool,
}

/// Build a compact schema-only context string for LLM prompts (no row data).
pub fn build_schema_context(catalog: &Catalog, max_tables: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for schema in &catalog.schemas {
        for table in schema.tables.as_deref().unwrap_or(&[]) {
            if count >= max_tables {
                return out;
            }
            let cols: Vec<String> = table
                .columns
                .iter()
                .map(|c| format!("{}: {}", c.name, c.type_name))
                .collect();
            out.push_str(&format!(
                "{}.{} ({})\n",
                schema.name,
                table.name,
                cols.join(", ")
            ));
            count += 1;
        }
    }
    out
}

/// A foreign key, for the AI schema context (`schema.table.column` →
/// `target_schema.target_table.target_column`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiForeignKey {
    pub schema: String,
    pub table: String,
    pub column: String,
    pub target_schema: String,
    pub target_table: String,
    pub target_column: String,
}

/// The schema description sent with a question, and how much of the
/// database it covers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchemaContext {
    pub text: String,
    pub tables_sent: usize,
    pub tables_total: usize,
    /// Schemas of the tables sent, most relevant table's schema first.
    pub schemas: Vec<String>,
}

/// Lowercase `text` and drop accents (Vietnamese included), so "Khách hàng"
/// and a column called `khach_hang` meet.
fn fold(text: &str) -> String {
    const GROUPS: [(char, &str); 12] = [
        ('a', "àáạảãâầấậẩẫăằắặẳẵ"),
        ('e', "èéẹẻẽêềếệểễ"),
        ('i', "ìíịỉĩ"),
        ('o', "òóọỏõôồốộổỗơờớợởỡ"),
        ('u', "ùúụủũưừứựửữ"),
        ('y', "ỳýỵỷỹ"),
        ('d', "đ"),
        ('c', "ç"),
        ('n', "ñ"),
        ('s', "ß"),
        ('a', "äåæ"),
        ('o', "öø"),
    ];
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| {
            GROUPS
                .iter()
                .find(|(_, set)| set.contains(c))
                .map_or(c, |(base, _)| *base)
        })
        .collect()
}

/// Everyday Vietnamese business terms (accents dropped) and the English
/// names tables and columns usually carry for them.
const SYNONYMS: &[(&str, &[&str])] = &[
    (
        "doanh thu",
        &["revenue", "sales", "total", "amount", "price"],
    ),
    ("khach hang", &["customer", "client"]),
    ("nguoi dung", &["user", "account"]),
    ("don hang", &["order"]),
    ("san pham", &["product", "item"]),
    ("hoa don", &["invoice", "bill"]),
    ("nhan vien", &["employee", "staff"]),
    ("thanh toan", &["payment", "transaction"]),
    ("gio hang", &["cart", "basket"]),
    ("ton kho", &["stock", "inventory"]),
    ("danh muc", &["category"]),
    ("nha cung cap", &["supplier", "vendor"]),
    ("dia chi", &["address"]),
    ("giam gia", &["discount", "coupon", "promotion"]),
    ("giao hang", &["shipment", "delivery", "shipping"]),
    ("luong", &["salary", "payroll"]),
    ("bai viet", &["post", "article"]),
    ("binh luan", &["comment", "review"]),
    ("danh gia", &["review", "rating"]),
    ("so luong", &["quantity", "count", "qty"]),
    ("gia", &["price", "cost"]),
    ("ngay", &["date", "day"]),
    ("thang", &["month", "date"]),
    ("nam", &["year", "date"]),
];

/// Lowercase words of `text` (letters, digits, `_`, accents dropped), plus
/// the parts of `snake_case` words.
fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in fold(text)
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
    {
        let word = word.to_owned();
        if word.contains('_') {
            out.extend(word.split('_').filter(|p| p.len() > 1).map(str::to_owned));
        }
        out.push(word);
    }
    out
}

/// [`words`] of the question, plus the English names of the Vietnamese
/// business terms it uses.
fn hint_words(hints: &str) -> Vec<String> {
    let mut out = words(hints);
    // Punctuation and line breaks become single spaces, so "khách hàng?"
    // still holds the phrase.
    let folded: String = fold(hints)
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let folded = format!(
        " {} ",
        folded.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    for (phrase, english) in SYNONYMS {
        if folded.contains(&format!(" {phrase} ")) {
            out.extend(english.iter().map(|w| (*w).to_owned()));
        }
    }
    out
}

/// Same word, ignoring a plural `s` / `es`.
fn same_word(a: &str, b: &str) -> bool {
    let stem = |w: &str| -> String {
        if let Some(s) = w.strip_suffix("ies") {
            format!("{s}y")
        } else if let Some(s) = w
            .strip_suffix("es")
            .filter(|s| s.ends_with(['s', 'x', 'h']))
        {
            s.to_owned()
        } else {
            w.strip_suffix('s').unwrap_or(w).to_owned()
        }
    };
    a == b || (a.len() > 2 && b.len() > 2 && stem(a) == stem(b))
}

/// What the catalog does not say about a column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AiColumnDetail {
    pub name: String,
    pub comment: Option<String>,
    pub default: Option<String>,
    pub unique: bool,
    /// First column of a (non-unique) index.
    pub indexed: bool,
    pub auto_increment: bool,
}

/// What the catalog does not say about a table: its comment, column
/// comments / defaults / indexes and CHECK rules.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AiTableDetail {
    pub schema: String,
    pub table: String,
    pub comment: Option<String>,
    pub columns: Vec<AiColumnDetail>,
    /// CHECK expressions (enum-like value lists live here).
    pub checks: Vec<String>,
}

/// At most `max` characters of `text`, on one line.
fn short(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = line.chars().take(max).collect();
    if line.chars().count() > max {
        out.push('…');
    }
    out
}

/// Describe the tables of `schemas` (every loaded schema when empty) for an
/// LLM prompt: columns with types, primary keys and foreign keys. Never row
/// data.
///
/// When the database has more than `max_tables` tables, the ones whose
/// names or columns appear in `hints` (the question and the recent
/// conversation) come first, then their foreign-key neighbours; the rest
/// fill the remaining room in catalog order.
pub fn build_focused_schema_context(
    catalog: &Catalog,
    schemas: &[&str],
    foreign_keys: &[AiForeignKey],
    hints: &str,
    max_tables: usize,
) -> SchemaContext {
    build_detailed_schema_context(
        catalog,
        schemas,
        foreign_keys,
        &[],
        hints,
        max_tables,
        usize::MAX,
    )
}

/// [`build_focused_schema_context`] with table / column `details`
/// (comments, defaults, indexes, CHECK rules) and a `max_chars` budget for
/// the whole text: the most relevant tables are written first and the rest
/// are left out once the budget is used.
pub fn build_detailed_schema_context(
    catalog: &Catalog,
    schemas: &[&str],
    foreign_keys: &[AiForeignKey],
    details: &[AiTableDetail],
    hints: &str,
    max_tables: usize,
    max_chars: usize,
) -> SchemaContext {
    let tables: Vec<(&str, &crate::TableMeta)> = catalog
        .schemas
        .iter()
        .filter(|s| schemas.is_empty() || schemas.contains(&s.name.as_str()))
        .flat_map(|s| s.tables.iter().flatten().map(move |t| (s.name.as_str(), t)))
        .collect();
    let total = tables.len();
    // Lookups by name, so large catalogs stay linear.
    let mut detail_map: HashMap<(&str, &str), &AiTableDetail> = HashMap::new();
    for d in details {
        detail_map
            .entry((d.schema.as_str(), d.table.as_str()))
            .or_insert(d);
    }
    let detail_of = |schema: &str, table: &str| detail_map.get(&(schema, table)).copied();
    let mut fk_map: HashMap<(&str, &str, &str), &AiForeignKey> = HashMap::new();
    for fk in foreign_keys {
        fk_map
            .entry((fk.schema.as_str(), fk.table.as_str(), fk.column.as_str()))
            .or_insert(fk);
    }
    let hint_words = hint_words(hints);
    let mentions = |w: &str| hint_words.iter().any(|h| same_word(h, w));
    let mut scores: Vec<i64> = tables
        .iter()
        .map(|(schema, t)| {
            if hint_words.is_empty() {
                return 0;
            }
            let name = fold(&t.name);
            let mut score = 0;
            if mentions(&name) {
                score += 10;
            }
            score += 4 * words(&name)
                .iter()
                .filter(|p| **p != name && mentions(p))
                .count() as i64;
            score += t
                .columns
                .iter()
                .filter(|c| mentions(&fold(&c.name)))
                .count()
                .min(5) as i64;
            if let Some(d) = detail_of(schema, &t.name) {
                // A comment is how people name a table ("Đơn hàng").
                let comment = d.comment.as_deref().map(words).unwrap_or_default();
                score += 3 * comment
                    .iter()
                    .filter(|w| w.len() > 2 && mentions(w))
                    .count()
                    .min(3) as i64;
                score += d
                    .columns
                    .iter()
                    .filter_map(|c| c.comment.as_deref())
                    .filter(|c| words(c).iter().any(|w| w.len() > 2 && mentions(w)))
                    .count()
                    .min(3) as i64;
            }
            score
        })
        .collect();
    let positions: HashMap<(&str, &str), usize> = tables
        .iter()
        .enumerate()
        .rev()
        .map(|(i, (s, t))| ((*s, t.name.as_str()), i))
        .collect();
    let index = |schema: &str, table: &str| positions.get(&(schema, table)).copied();
    let edges: Vec<(usize, usize)> = foreign_keys
        .iter()
        .filter_map(|fk| {
            Some((
                index(&fk.schema, &fk.table)?,
                index(&fk.target_schema, &fk.target_table)?,
            ))
        })
        .collect();
    // Hop 1: neighbours of every relevant table.
    let base = scores.clone();
    for &(a, b) in &edges {
        if base[a] > 0 {
            scores[b] += 3;
        }
        if base[b] > 0 {
            scores[a] += 3;
        }
    }
    // A table that links two relevant ones (a junction table) is needed to
    // join them.
    let mut relevant_targets: Vec<Vec<usize>> = vec![Vec::new(); total];
    for &(a, b) in &edges {
        if base[b] > 0 {
            relevant_targets[a].push(b);
        }
    }
    for (score, targets) in scores.iter_mut().zip(&mut relevant_targets) {
        targets.sort_unstable();
        targets.dedup();
        if targets.len() >= 2 {
            *score += 4;
        }
    }
    // Hop 2: one more step from what hop 1 pulled in.
    let hop1 = scores.clone();
    for &(a, b) in &edges {
        if hop1[a] > base[a] && base[b] == 0 && hop1[b] == base[b] {
            scores[b] += 1;
        }
        if hop1[b] > base[b] && base[a] == 0 && hop1[a] == base[a] {
            scores[a] += 1;
        }
    }
    let mut order: Vec<usize> = (0..total).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(scores[i]));

    let describe = |i: usize| -> String {
        let (schema, table) = tables[i];
        let detail = detail_of(schema, &table.name);
        let cols: Vec<String> = table
            .columns
            .iter()
            .map(|c| {
                let mut col = format!("{} {}", c.name, c.type_name);
                if c.primary_key {
                    col.push_str(" PK");
                } else if !c.nullable {
                    col.push_str(" NOT NULL");
                }
                if let Some(fk) = fk_map.get(&(schema, table.name.as_str(), c.name.as_str())) {
                    col.push_str(&format!(
                        " → {}.{}.{}",
                        fk.target_schema, fk.target_table, fk.target_column
                    ));
                }
                if let Some(d) = detail.and_then(|d| d.columns.iter().find(|d| d.name == c.name)) {
                    if d.unique && !c.primary_key {
                        col.push_str(" UNIQUE");
                    }
                    if d.indexed {
                        col.push_str(" INDEXED");
                    }
                    if d.auto_increment && !c.primary_key {
                        col.push_str(" AUTO");
                    }
                    if let Some(default) = d.default.as_deref().filter(|d| !d.is_empty()) {
                        col.push_str(&format!(" DEFAULT {}", short(default, 40)));
                    }
                    if let Some(comment) = d.comment.as_deref().filter(|c| !c.is_empty()) {
                        col.push_str(&format!(" -- {}", short(comment, 60)));
                    }
                }
                col
            })
            .collect();
        let mut line = format!(
            "{schema}.{}{} ({})",
            table.name,
            if table.view { " [view]" } else { "" },
            cols.join(", ")
        );
        if let Some(d) = detail {
            for check in d.checks.iter().take(4) {
                line.push_str(&format!(" CHECK ({})", short(check, 120)));
            }
            if let Some(comment) = d.comment.as_deref().filter(|c| !c.is_empty()) {
                line.push_str(&format!("  -- {}", short(comment, 100)));
            }
        }
        line.push('\n');
        line
    };

    // Below this much room left, no further table would fit.
    const MIN_LINE: usize = 32;
    // Tables tried in a row without fitting before the rest is given up.
    const MAX_SKIPS: usize = 200;
    let mut skipped = 0usize;
    let mut used = 0usize;
    let mut chosen: Vec<(usize, String)> = Vec::new();
    for i in order {
        if chosen.len() >= max_tables || max_chars.saturating_sub(used) < MIN_LINE {
            break;
        }
        let line = describe(i);
        // The most relevant table is always sent, however long.
        if !chosen.is_empty() && used + line.len() > max_chars {
            skipped += 1;
            if skipped >= MAX_SKIPS {
                break;
            }
            continue;
        }
        skipped = 0;
        used += line.len();
        chosen.push((i, line));
    }
    let mut schemas: Vec<String> = Vec::new();
    for (i, _) in &chosen {
        let schema = tables[*i].0;
        if !schemas.iter().any(|s| s == schema) {
            schemas.push(schema.to_owned());
        }
    }
    chosen.sort_unstable_by_key(|(i, _)| *i);
    let mut text = String::new();
    for (_, line) in &chosen {
        text.push_str(line);
    }
    if chosen.len() < total {
        text.push_str(&format!(
            "({} more tables not shown; ask the user for their names if needed)\n",
            total - chosen.len()
        ));
    }
    SchemaContext {
        text,
        tables_sent: chosen.len(),
        tables_total: total,
        schemas,
    }
}

/// Tables and qualified columns of `sql` that the catalog does not have:
/// a model that invents names shows up here. Only loaded schemas count, so
/// nothing is reported for a table whose schema is still unknown.
pub fn unknown_references(sql: &str, dialect: Dialect, catalog: &Catalog) -> Vec<String> {
    use crate::complete::Lookup;
    let mut out: Vec<String> = Vec::new();
    for stmt in split(sql, dialect) {
        let parsed = parse_statement(&stmt.text, dialect);
        let cte_names: Vec<String> = parsed.ctes.iter().map(|c| c.name.to_lowercase()).collect();
        for tref in &parsed.table_refs {
            if tref.is_cte || cte_names.contains(&tref.table.to_lowercase()) {
                continue;
            }
            match catalog.find_table(tref.schema.as_deref(), &tref.table) {
                Lookup::Unknown => {
                    let name = match &tref.schema {
                        Some(s) => format!("{s}.{}", tref.table),
                        None => tref.table.clone(),
                    };
                    let msg = format!("table `{name}`");
                    if !out.contains(&msg) {
                        out.push(msg);
                    }
                }
                Lookup::Found(table) => {
                    for cref in parsed.column_refs.iter().filter(|c| !c.is_star) {
                        let Some(q) = &cref.qualifier else { continue };
                        let exposed = tref.alias.as_deref().unwrap_or(&tref.table);
                        if !q.eq_ignore_ascii_case(exposed) {
                            continue;
                        }
                        if !table
                            .columns
                            .iter()
                            .any(|c| c.name.eq_ignore_ascii_case(&cref.column))
                        {
                            let msg = format!("column `{}.{}`", table.name, cref.column);
                            if !out.contains(&msg) {
                                out.push(msg);
                            }
                        }
                    }
                }
                Lookup::NotLoaded(_) => {}
            }
        }
    }
    out
}

/// Validate AI-generated SQL using the S9 fault-tolerant parser and `analyze`.
///
/// The script is split into statements and every one of them is checked: it is
/// safe to preview only if each statement parses cleanly and is a read-only
/// query. Anything else (DML, DDL, data-modifying CTEs, `SELECT ... INTO`,
/// procedure calls, statements that cannot be classified, an empty script)
/// makes the whole script unsafe. `analysis` describes the first unsafe
/// statement, or the first statement when all are safe.
pub fn validate_generated_sql(sql: &str, dialect: Dialect) -> AiSqlValidation {
    let statements = split(sql, dialect);
    let mut syntax_errors = Vec::new();
    let mut first: Option<Analysis> = None;
    let mut first_unsafe: Option<Analysis> = None;
    for stmt in &statements {
        let parsed = parse_statement(&stmt.text, dialect);
        let analysis = analyze(&stmt.text, dialect);
        let read_only = is_read_only(&stmt.text, dialect, &parsed, &analysis);
        syntax_errors.extend(parsed.errors.into_iter().map(|e| e.message));
        if !read_only && first_unsafe.is_none() {
            first_unsafe = Some(analysis.clone());
        }
        first.get_or_insert(analysis);
    }
    let all_read_only = first_unsafe.is_none() && !statements.is_empty();
    let analysis = first_unsafe
        .or(first)
        .unwrap_or_else(|| analyze(sql, dialect));
    let is_safe_to_preview = syntax_errors.is_empty() && all_read_only;
    AiSqlValidation {
        analysis,
        syntax_errors,
        is_safe_to_preview,
    }
}

/// Whether one statement only reads data.
fn is_read_only(
    sql: &str,
    dialect: Dialect,
    parsed: &ParsedStatement,
    analysis: &Analysis,
) -> bool {
    if analysis.kind != StatementKind::Query || analysis.modifies || analysis.danger.is_some() {
        return false;
    }
    // Every query block (CTE bodies, subqueries) must be a read as well:
    // `WITH x AS (DELETE ... RETURNING *) SELECT ...` modifies data.
    let writes = ["INSERT", "UPDATE", "DELETE", "MERGE", "REPLACE", "UPSERT"];
    if parsed
        .scopes
        .iter()
        .any(|s| writes.contains(&s.keyword.as_str()))
    {
        return false;
    }
    let tokens: Vec<Token> = Lexer::new(sql, dialect)
        .filter(|t| !t.is_trivia())
        .collect();
    let word = |i: usize| {
        tokens
            .get(i)
            .filter(|t| t.kind == TokenKind::Word)
            .map(|t| t.text(sql).to_ascii_uppercase())
            .unwrap_or_default()
    };
    // A statement keyword right after `(` that the parser did not open a block for.
    for i in 1..tokens.len() {
        if tokens[i - 1].kind == TokenKind::Punct
            && tokens[i - 1].text(sql) == "("
            && writes.contains(&word(i).as_str())
        {
            return false;
        }
    }
    match analysis.keyword.as_str() {
        // SELECT ... INTO creates a table / writes a file or variables.
        "SELECT" => !(0..tokens.len()).any(|i| word(i) == "INTO"),
        // EXPLAIN ANALYZE runs the statement: it must be read-only itself.
        "EXPLAIN" => {
            let inner = (1..tokens.len()).find(|&i| {
                matches!(
                    word(i).as_str(),
                    "SELECT"
                        | "WITH"
                        | "VALUES"
                        | "TABLE"
                        | "INSERT"
                        | "UPDATE"
                        | "DELETE"
                        | "MERGE"
                )
            });
            match inner {
                Some(i) => {
                    let rest = &sql[tokens[i].range.start..];
                    let inner_parsed = parse_statement(rest, dialect);
                    let inner_analysis = analyze(rest, dialect);
                    is_read_only(rest, dialect, &inner_parsed, &inner_analysis)
                }
                None => true,
            }
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColumnMeta, SchemaMeta, TableMeta};

    #[test]
    fn validates_ai_sql_and_builds_schema_context() {
        let cat = Catalog {
            default_schema: Some("public".into()),
            schemas: vec![SchemaMeta {
                name: "public".into(),
                tables: Some(vec![TableMeta {
                    name: "users".into(),
                    view: false,
                    columns: vec![ColumnMeta {
                        name: "id".into(),
                        type_name: "int4".into(),
                        nullable: false,
                        primary_key: true,
                    }],
                }]),
            }],
            ..Default::default()
        };
        let ctx = build_schema_context(&cat, 10);
        assert!(ctx.contains("public.users (id: int4)"));

        let safe = validate_generated_sql("SELECT id FROM users", Dialect::Postgres);
        assert!(safe.is_safe_to_preview);

        let dangerous = validate_generated_sql("DROP TABLE users", Dialect::Postgres);
        assert!(!dangerous.is_safe_to_preview);
    }

    fn table(name: &str, cols: &[&str]) -> TableMeta {
        TableMeta {
            name: name.into(),
            view: false,
            columns: cols
                .iter()
                .map(|c| ColumnMeta {
                    name: (*c).into(),
                    type_name: "int".into(),
                    nullable: true,
                    primary_key: *c == "id",
                })
                .collect(),
        }
    }

    fn shop() -> Catalog {
        Catalog {
            default_schema: Some("public".into()),
            schemas: vec![
                SchemaMeta {
                    name: "public".into(),
                    tables: Some(vec![
                        table("audit_log", &["id", "at"]),
                        table("customers", &["id", "name"]),
                        table("orders", &["id", "customer_id", "total"]),
                        table("settings", &["id", "key"]),
                        table("sessions", &["id", "token"]),
                    ]),
                },
                SchemaMeta {
                    name: "billing".into(),
                    tables: Some(vec![table("invoices", &["id", "order_id"])]),
                },
                SchemaMeta {
                    name: "not_loaded".into(),
                    tables: None,
                },
            ],
            ..Default::default()
        }
    }

    fn fk(table: &str, column: &str, target: &str) -> AiForeignKey {
        AiForeignKey {
            schema: "public".into(),
            table: table.into(),
            column: column.into(),
            target_schema: "public".into(),
            target_table: target.into(),
            target_column: "id".into(),
        }
    }

    #[test]
    fn focused_context_sends_everything_when_it_fits() {
        let fks = [fk("orders", "customer_id", "customers")];
        let ctx = build_focused_schema_context(&shop(), &[], &fks, "", 50);
        assert_eq!((ctx.tables_sent, ctx.tables_total), (6, 6));
        assert!(ctx.text.contains(
            "public.orders (id int PK, customer_id int → public.customers.id, total int)"
        ));
        assert!(ctx.text.contains("billing.invoices"));
        assert!(!ctx.text.contains("more tables"));
    }

    #[test]
    fn focused_context_is_limited_to_the_schemas_in_scope() {
        let ctx = build_focused_schema_context(&shop(), &["billing"], &[], "", 50);
        assert_eq!((ctx.tables_sent, ctx.tables_total), (1, 1));
        assert!(ctx.text.starts_with("billing.invoices"));
    }

    #[test]
    fn focused_context_prefers_mentioned_tables_and_their_neighbours() {
        let fks = [fk("orders", "customer_id", "customers")];
        // "order" (singular) still matches `orders`; `customers` comes in
        // through the foreign key.
        let ctx =
            build_focused_schema_context(&shop(), &["public"], &fks, "total of each order", 2);
        assert_eq!((ctx.tables_sent, ctx.tables_total), (2, 5));
        assert!(ctx.text.contains("public.orders"));
        assert!(ctx.text.contains("public.customers"));
        assert!(!ctx.text.contains("audit_log"));
        assert!(ctx.text.contains("3 more tables not shown"));
    }

    #[test]
    fn plural_forms_match() {
        assert!(same_word("category", "categories"));
        assert!(same_word("box", "boxes"));
        assert!(same_word("order", "orders"));
        assert!(!same_word("id", "is"));
    }

    #[test]
    fn every_statement_must_be_read_only() {
        let safe = |sql: &str| validate_generated_sql(sql, Dialect::Postgres).is_safe_to_preview;
        assert!(!safe("SELECT 1; DELETE FROM users"));
        assert!(!safe("SELECT id FROM users; DROP TABLE users"));
        assert!(!safe("SELECT 1; UPDATE users SET id = 1 WHERE id = 2"));
        assert!(!safe("INSERT INTO users VALUES (1)"));
        assert!(!safe(
            "WITH x AS (DELETE FROM users RETURNING *) SELECT * FROM x"
        ));
        assert!(!safe("CALL do_things()"));
        assert!(!safe(""));
        assert!(!safe("SELECT * INTO backup FROM users"));
        assert!(!safe("EXPLAIN ANALYZE DELETE FROM users WHERE id = 1"));
        assert!(safe("EXPLAIN ANALYZE SELECT * FROM users"));
        assert!(safe("SELECT 1; SELECT id FROM users;"));
        assert!(safe("WITH c AS (SELECT id FROM users) SELECT * FROM c"));
        let v = validate_generated_sql("SELECT 1; DELETE FROM users", Dialect::Postgres);
        assert_eq!(v.analysis.keyword, "DELETE");
    }

    #[test]
    fn vietnamese_questions_find_english_tables() {
        let fks = [fk("orders", "customer_id", "customers")];
        let ctx = build_focused_schema_context(
            &shop(),
            &["public"],
            &fks,
            "Doanh thu theo tháng của từng khách hàng",
            2,
        );
        assert!(ctx.text.contains("public.customers"), "{}", ctx.text);
        assert!(ctx.text.contains("public.orders"), "{}", ctx.text);
        assert_eq!(fold("Đơn hàng Việt"), "don hang viet");
    }

    #[test]
    fn vietnamese_phrases_match_before_punctuation() {
        for question in [
            "Doanh thu của từng khách hàng?",
            "Liệt kê khách hàng, đơn hàng.",
            "khách   hàng",
        ] {
            let words = hint_words(question);
            assert!(
                words.iter().any(|w| w == "customer"),
                "{question}: {words:?}"
            );
        }
        let ctx = build_focused_schema_context(
            &shop(),
            &["public"],
            &[],
            "Doanh thu của từng khách hàng?",
            1,
        );
        assert!(ctx.text.contains("public.customers"), "{}", ctx.text);
        assert_eq!(ctx.schemas, vec!["public".to_owned()]);
    }

    #[test]
    fn comments_name_tables_and_columns() {
        let detail = AiTableDetail {
            schema: "public".into(),
            table: "settings".into(),
            comment: Some("Cấu hình hóa đơn".into()),
            columns: vec![AiColumnDetail {
                name: "key".into(),
                comment: Some("tên khóa".into()),
                default: Some("'x'".into()),
                unique: true,
                indexed: false,
                auto_increment: false,
            }],
            checks: vec!["key <> ''".into()],
        };
        let ctx = build_detailed_schema_context(
            &shop(),
            &["public"],
            &[],
            &[detail],
            "cấu hình hóa đơn",
            1,
            usize::MAX,
        );
        assert!(ctx.text.starts_with("public.settings"), "{}", ctx.text);
        assert!(ctx.text.contains("key int UNIQUE DEFAULT 'x' -- tên khóa"));
        assert!(ctx.text.contains("CHECK (key <> '')"));
        assert!(ctx.text.contains("-- Cấu hình hóa đơn"));
    }

    #[test]
    fn junction_tables_come_with_the_tables_they_join() {
        let mut cat = shop();
        let public = &mut cat.schemas[0];
        public
            .tables
            .as_mut()
            .unwrap()
            .push(table("customer_tags", &["customer_id", "order_id"]));
        let fks = [
            fk("customer_tags", "customer_id", "customers"),
            fk("customer_tags", "order_id", "orders"),
        ];
        let ctx = build_focused_schema_context(&cat, &["public"], &fks, "customers orders", 3);
        assert!(ctx.text.contains("public.customer_tags"), "{}", ctx.text);
    }

    #[test]
    fn the_character_budget_limits_the_tables() {
        let ctx = build_detailed_schema_context(&shop(), &["public"], &[], &[], "orders", 50, 80);
        assert!(ctx.tables_sent < 5);
        assert!(ctx.text.contains("public.orders"));
    }

    #[test]
    fn invented_names_are_reported() {
        let cat = shop();
        let bad = unknown_references(
            "SELECT o.total, o.nope FROM orders o JOIN ghosts g ON g.id = o.id",
            Dialect::Postgres,
            &cat,
        );
        assert!(bad.contains(&"table `ghosts`".to_owned()), "{bad:?}");
        assert!(bad.contains(&"column `orders.nope`".to_owned()), "{bad:?}");
        let ok = unknown_references(
            "WITH c AS (SELECT id FROM orders) SELECT c.id FROM c",
            Dialect::Postgres,
            &cat,
        );
        assert!(ok.is_empty(), "{ok:?}");
    }
}
