//! Join suggestions from foreign keys: related tables after `JOIN`, whole
//! conditions after `ON`.

use std::collections::HashSet;

use super::{
    Builder, Catalog, Item, ItemKind, Lookup, SchemaMeta, TableRef, ident, is_clause_word,
    is_keyword, quote_if_needed, table_refs,
};
use crate::Dialect;
use crate::lexer::{Token, TokenKind};

/// A foreign key: `schema.table (columns) → target_schema.target_table`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForeignKeyMeta {
    pub name: String,
    pub schema: String,
    pub table: String,
    pub target_schema: String,
    pub target_table: String,
    /// `(source column, target column)` pairs, in key order.
    pub columns: Vec<(String, String)>,
}

/// One column of a foreign key, as the drivers list them: the rows of a key
/// are next to each other, in key order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForeignKeyColumn {
    pub constraint: String,
    pub table: String,
    pub column: String,
    pub target_schema: String,
    pub target_table: String,
    pub target_column: String,
}

impl ForeignKeyMeta {
    /// The keys declared in `schema`. Keys without a usable column pair and
    /// repeated keys are left out.
    pub fn group(schema: &str, rows: impl IntoIterator<Item = ForeignKeyColumn>) -> Vec<Self> {
        let mut keys: Vec<Self> = Vec::new();
        for row in rows {
            let pair = (row.column, row.target_column);
            match keys.last_mut() {
                Some(k) if k.name == row.constraint && k.table == row.table => k.columns.push(pair),
                _ => keys.push(Self {
                    name: row.constraint,
                    schema: schema.to_owned(),
                    table: row.table,
                    target_schema: row.target_schema,
                    target_table: row.target_table,
                    columns: vec![pair],
                }),
            }
        }
        let mut seen = HashSet::new();
        keys.retain(|k| {
            k.columns
                .iter()
                .all(|(a, b)| !a.is_empty() && !b.is_empty())
                && seen.insert((
                    k.table.clone(),
                    k.target_schema.clone(),
                    k.target_table.clone(),
                    k.columns.clone(),
                ))
        });
        keys
    }
}

/// Tokens of the `FROM` clause that `before` (the tokens up to the cursor)
/// ends in, without what its parentheses hold. Subqueries, outer queries and
/// other `UNION` branches stay out, and so does what a comma separates from the
/// cursor: a condition here cannot name their tables, or would mean something
/// else.
fn from_clause<'t>(sql: &str, before: &[&'t Token]) -> Vec<&'t Token> {
    let mut depth = 0;
    let mut start = None;
    for (i, t) in before.iter().enumerate().rev() {
        if t.kind == TokenKind::Punct {
            match t.text(sql) {
                ")" => depth += 1,
                "(" if depth == 0 => return Vec::new(),
                "(" => depth -= 1,
                _ => {}
            }
        } else if depth == 0 {
            if t.is_word(sql, "UPDATE") || is_from(sql, before, i) {
                start = Some(i);
                break;
            }
            if t.is_word(sql, "SELECT") {
                return Vec::new();
            }
        }
    }
    let Some(start) = start else {
        return Vec::new();
    };

    let mut clause = Vec::new();
    for (i, t) in before.iter().enumerate().skip(start) {
        let punct = (t.kind == TokenKind::Punct).then(|| t.text(sql));
        if punct == Some(")") {
            depth -= 1;
        }
        if depth == 0 && (!t.is_word(sql, "FROM") || is_from(sql, before, i)) {
            clause.push(*t);
        }
        if punct == Some("(") {
            depth += 1;
        }
    }
    // `FROM a, b JOIN`: the join belongs to `b` alone, and its condition
    // cannot name `a`.
    let comma = |t: &&Token| t.kind == TokenKind::Punct && t.text(sql) == ",";
    if let Some(comma) = clause.iter().rposition(comma) {
        clause.drain(1..=comma);
    }
    clause
}

/// Tables a `FROM` clause names, except common table expressions.
fn real_tables(sql: &str, clause: &[&Token], ctes: &[String]) -> Vec<TableRef> {
    let mut refs = table_refs(sql, clause);
    refs.retain(|r| r.schema.is_some() || !ctes.iter().any(|c| c.eq_ignore_ascii_case(&r.name)));
    refs
}

/// Tables a new join at the cursor can refer to.
pub(super) fn joinable(sql: &str, before: &[&Token], ctes: &[String]) -> Vec<TableRef> {
    real_tables(sql, &from_clause(sql, before), ctes)
}

/// The table whose `ON` the cursor follows, and the tables before it.
pub(super) fn joined(
    sql: &str,
    before: &[&Token],
    ctes: &[String],
) -> Option<(TableRef, Vec<TableRef>)> {
    before.last().filter(|t| t.is_word(sql, "ON"))?;
    let clause = from_clause(sql, before);
    let join = clause.iter().rposition(|t| t.is_word(sql, "JOIN"))?;
    let new = real_tables(sql, &clause[join..], ctes).pop()?;
    Some((new, real_tables(sql, &clause[..join], ctes)))
}

/// Whether a table with its alias and `ON` fits at the cursor: after a `JOIN`
/// that has a condition, unless the rest of that join (`next`) follows.
pub(super) fn takes_whole_join(sql: &str, before: &[&Token], next: Option<&&Token>) -> bool {
    let Some((join, head)) = before.split_last() else {
        return false;
    };
    let unconditional = head
        .iter()
        .rev()
        .find(|t| {
            !["INNER", "LEFT", "RIGHT", "FULL", "OUTER"]
                .iter()
                .any(|w| t.is_word(sql, w))
        })
        .is_some_and(|t| t.is_word(sql, "CROSS") || t.is_word(sql, "NATURAL"));
    let continues = next.is_some_and(|t| {
        ["AS", "ON", "USING"].iter().any(|w| t.is_word(sql, w))
            || ident(sql, t)
                .is_some_and(|name| t.kind == TokenKind::QuotedIdent || !is_clause_word(&name))
    });
    join.is_word(sql, "JOIN") && !unconditional && !continues
}

/// Whether token `i` starts a `FROM` clause (`IS DISTINCT FROM` does not).
fn is_from(sql: &str, tokens: &[&Token], i: usize) -> bool {
    tokens[i].is_word(sql, "FROM") && !(i > 0 && tokens[i - 1].is_word(sql, "DISTINCT"))
}

/// A foreign key seen from one of its tables: the table at the other end.
struct Link<'k> {
    schema: &'k str,
    table: &'k str,
    /// `(column of that table, column of this one)`.
    columns: Vec<(&'k str, &'k str)>,
}

impl<'a> Builder<'a> {
    /// Tables related to `refs` by a foreign key, with their whole join:
    /// those of the nearest table first.
    pub(super) fn related_tables(
        &mut self,
        refs: &[TableRef],
        taken: &HashSet<String>,
        ctes: &[String],
    ) {
        for known in refs.iter().rev() {
            let mut links = self.links_of(known);
            links.sort_by_key(|link| link.table);
            for link in links {
                let alias = free_alias(link.table, self.dialect, taken);
                let on = self.condition(&alias, &known.called(self.dialect), &link.columns);
                let table = self.table_name(&link, ctes);
                self.items.push(Item {
                    label: link.table.to_owned(),
                    kind: ItemKind::Join,
                    detail: shorten(&format!("ON {on}"), MAX_SHOWN),
                    insert: format!("{table} {alias} ON {on}"),
                });
            }
        }
    }

    /// Conditions between the table just joined and each table before it,
    /// nearest first.
    pub(super) fn join_conditions(&mut self, new: &TableRef, earlier: &[TableRef]) {
        let (schema, table) = self.locate(new);
        for known in earlier.iter().rev() {
            for link in self.links_of(known) {
                if link.schema != schema || !self.same_table(link.table, &table) {
                    continue;
                }
                let on = self.condition(
                    &new.called(self.dialect),
                    &known.called(self.dialect),
                    &link.columns,
                );
                self.items.push(Item {
                    label: shorten(&on, MAX_SHOWN),
                    kind: ItemKind::Join,
                    detail: "foreign key".to_owned(),
                    insert: on,
                });
            }
        }
    }

    /// The schema and name of the table `r` means, by the rules of
    /// [`Catalog::find_table_in`].
    fn locate(&self, r: &TableRef) -> (String, String) {
        let find = |s: &SchemaMeta| match self.catalog.find_table(Some(&s.name), &r.name) {
            Lookup::Found(t) => Some(t.name.clone()),
            _ => None,
        };
        let default = self.default_schema.and_then(|d| self.catalog.schema(d));
        let schema = match &r.schema {
            Some(name) => self.catalog.schema(name),
            None => default
                .filter(|s| s.tables.is_none() || find(s).is_some())
                .or_else(|| self.catalog.schemas.iter().find(|s| find(s).is_some()))
                // Not listed (yet): a plain name still means the default schema.
                .or(default),
        };
        let table = schema.and_then(find).unwrap_or_else(|| r.name.clone());
        let schema = schema.map(|s| s.name.clone()).or(r.schema.clone());
        (schema.unwrap_or_default(), table)
    }

    /// Whether a key's table name means `table`. MySQL and SQLite may report
    /// it as the key was typed, in another case.
    fn same_table(&self, name: &str, table: &str) -> bool {
        name == table
            || (matches!(self.dialect, Dialect::MySql | Dialect::Sqlite)
                && name.eq_ignore_ascii_case(table))
    }

    /// The table at the other end, with its schema where the plain name would
    /// mean another table.
    fn table_name(&self, link: &Link, ctes: &[String]) -> String {
        let table = quote_if_needed(link.table, self.dialect);
        let shadowed = ctes.iter().any(|c| c.eq_ignore_ascii_case(link.table));
        if self.default_schema == Some(link.schema) && !shadowed {
            return table;
        }
        format!("{}.{table}", quote_if_needed(link.schema, self.dialect))
    }

    /// `new.a = known.b AND …`, for names that are SQL already.
    fn condition(&self, new: &str, known: &str, columns: &[(&str, &str)]) -> String {
        let quote = |name: &str| quote_if_needed(name, self.dialect);
        let parts: Vec<String> = columns
            .iter()
            .map(|(a, b)| format!("{new}.{} = {known}.{}", quote(a), quote(b)))
            .collect();
        parts.join(" AND ")
    }

    /// Both ends count: a table that refers to itself has two links.
    fn links_of(&self, r: &TableRef) -> Vec<Link<'a>> {
        let mut links = Vec::new();
        let catalog: &'a Catalog = self.catalog;
        let (schema, table) = self.locate(r);
        for key in &catalog.foreign_keys {
            let columns = key.columns.iter();
            if key.schema == schema && self.same_table(&key.table, &table) {
                links.push(Link {
                    schema: &key.target_schema,
                    table: &key.target_table,
                    columns: columns.clone().map(|(a, b)| (&**b, &**a)).collect(),
                });
            }
            if key.target_schema == schema && self.same_table(&key.target_table, &table) {
                links.push(Link {
                    schema: &key.schema,
                    table: &key.table,
                    columns: columns.map(|(a, b)| (&**a, &**b)).collect(),
                });
            }
        }
        links
    }
}

impl TableRef {
    /// What the statement calls this table, as SQL. An unquoted name stays as
    /// typed: quoting it could change what it means.
    fn called(&self, dialect: Dialect) -> String {
        let name = self.alias.as_ref().unwrap_or(&self.name);
        if self.quoted {
            quote_if_needed(name, dialect)
        } else {
            name.clone()
        }
    }
}

/// The initials of `table`, numbered from 2 when they are taken or a keyword.
fn free_alias(table: &str, dialect: Dialect, taken: &HashSet<String>) -> String {
    let short = initials(table);
    if !taken.contains(&short) && !is_keyword(&short, dialect) {
        return short;
    }
    (2..)
        .map(|n| format!("{short}{n}"))
        .find(|alias| !taken.contains(alias))
        .expect("some number is free")
}

/// Lower-case names a new alias would clash with: tables, aliases, derived
/// tables and common table expressions anywhere in the statement.
pub(super) fn taken_names(sql: &str, words: &[&Token], ctes: &[String]) -> HashSet<String> {
    let mut taken: HashSet<String> = ctes.iter().map(|c| c.to_lowercase()).collect();
    for r in table_refs(sql, words) {
        taken.insert(r.name.to_lowercase());
        taken.extend(r.alias.map(|a| a.to_lowercase()));
    }
    // `(SELECT …) x`, `(SELECT …) AS x`.
    for (i, t) in words.iter().enumerate() {
        if t.kind == TokenKind::Punct && t.text(sql) == ")" {
            let named = words.get(i + 1).is_some_and(|t| t.is_word(sql, "AS"));
            let name = words.get(i + 1 + usize::from(named));
            taken.extend(name.and_then(|t| ident(sql, t)).map(|n| n.to_lowercase()));
        }
    }
    taken
}

/// Longest condition shown in the list, in characters.
const MAX_SHOWN: usize = 48;

/// `text` with its middle left out when it is longer than `max` characters.
fn shorten(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_owned();
    }
    let kept = max.saturating_sub(1);
    let head = kept / 2;
    let tail = chars.len() - (kept - head);
    chars[..head]
        .iter()
        .chain(['…'].iter())
        .chain(&chars[tail..])
        .collect()
}

/// `order_items`, `OrderItems` → `oi`; `t` for a name without ASCII letters
/// at the start of a word.
fn initials(table: &str) -> String {
    let mut out = String::new();
    let mut previous = ' ';
    for c in table.chars() {
        let starts_word =
            !previous.is_alphanumeric() || (previous.is_lowercase() && c.is_uppercase());
        if starts_word && c.is_ascii_alphabetic() {
            out.push(c.to_ascii_lowercase());
        }
        previous = c;
    }
    if out.is_empty() { "t".to_owned() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::complete::{ColumnMeta, Completion, TableMeta, complete, complete_in};

    fn table(name: &str, columns: &[&str]) -> TableMeta {
        TableMeta {
            name: name.into(),
            view: false,
            columns: columns
                .iter()
                .map(|c| ColumnMeta {
                    name: (*c).into(),
                    type_name: "int4".into(),
                    nullable: *c != "id",
                    primary_key: *c == "id",
                })
                .collect(),
        }
    }

    /// `from`/`to` are `table.column`, in `public`.
    fn key(from: &str, to: &str) -> ForeignKeyMeta {
        let (table, column) = from.split_once('.').unwrap();
        let (target_table, target_column) = to.split_once('.').unwrap();
        ForeignKeyMeta {
            name: format!("{table}_{column}_fkey"),
            schema: "public".into(),
            table: table.into(),
            target_schema: "public".into(),
            target_table: target_table.into(),
            columns: vec![(column.into(), target_column.into())],
        }
    }

    fn shop() -> Catalog {
        Catalog {
            default_schema: Some("public".into()),
            schemas: vec![SchemaMeta {
                name: "public".into(),
                tables: Some(vec![
                    table("customers", &["id", "name", "country_id"]),
                    table("orders", &["id", "customer_id"]),
                    table("order_items", &["id", "order_id"]),
                    table("countries", &["id"]),
                    table("cats", &["id"]),
                ]),
            }],
            foreign_keys: vec![
                key("orders.customer_id", "customers.id"),
                key("order_items.order_id", "orders.id"),
                key("customers.country_id", "countries.id"),
            ],
        }
    }

    /// Complete at the `|` marker.
    fn at_in(sql: &str, dialect: Dialect, catalog: &Catalog) -> Completion {
        let offset = sql.find('|').expect("cursor marker");
        complete(&sql.replace('|', ""), offset, dialect, catalog)
    }

    fn at(sql: &str) -> Completion {
        at_in(sql, Dialect::Postgres, &shop())
    }

    fn inserts(c: &Completion) -> Vec<&str> {
        let joins = c.items.iter().filter(|i| i.kind == ItemKind::Join);
        joins.map(|i| i.insert.as_str()).collect()
    }

    /// Positions this feature leaves alone, with keys known and unknown.
    #[test]
    fn unrelated_positions_are_unchanged() {
        let unknown = Catalog {
            foreign_keys: Vec::new(),
            ..shop()
        };
        for sql in [
            "SELECT * FROM cats c JOIN |",
            "SELECT * FROM cats c JOIN countries n ON |",
            "SELECT * FROM orders o JOIN customers c ON c.|",
            "SELECT * FROM orders o JOIN public.|",
            "SELECT * FROM orders o JOIN customers c ON c.id = o.customer_id AND |",
            "SELECT * FROM |",
            "SELECT * FROM orders, |",
            "SELECT * FROM orders o WHERE |",
            "JOIN |",
            "ON |",
        ] {
            let got = at(sql);
            assert_eq!(got, at_in(sql, Dialect::Postgres, &unknown), "{sql}");
            assert!(!got.items.is_empty(), "{sql}");
        }
        let sql = "SELECT * FROM orders o JOIN |";
        assert!(inserts(&at_in(sql, Dialect::Postgres, &unknown)).is_empty());
    }

    #[test]
    fn join_follows_incoming_keys() {
        assert!(
            inserts(&at("SELECT * FROM orders o JOIN |"))
                .contains(&"order_items oi ON oi.order_id = o.id")
        );
    }

    #[test]
    fn related_tables_come_first() {
        let kinds = |c: &Completion| -> Vec<(String, ItemKind)> {
            c.items.iter().map(|i| (i.label.clone(), i.kind)).collect()
        };
        let c = at("SELECT * FROM orders o JOIN |");
        let all = kinds(&c);
        assert_eq!(
            all[..2],
            [
                ("customers".into(), ItemKind::Join),
                ("order_items".into(), ItemKind::Join)
            ]
        );
        for table in ["customers", "order_items", "cats"] {
            assert!(all.contains(&(table.into(), ItemKind::Table)), "{table}");
        }

        // `cats` matches as well and is shorter.
        let sql = "SELECT * FROM orders o JOIN c|";
        let c = at(sql);
        assert_eq!(kinds(&c)[0], ("customers".into(), ItemKind::Join));
        assert!(kinds(&c).contains(&("customers".into(), ItemKind::Table)));
        assert_eq!(c.replace, sql.len() - 2..sql.len() - 1);
    }

    #[test]
    fn nearest_table_comes_first() {
        let c = at(
            "SELECT * FROM order_items oi JOIN orders o ON o.id = oi.order_id \
                    JOIN customers c ON c.id = o.customer_id JOIN |",
        );
        let labels: Vec<&str> = c
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::Join)
            .map(|i| i.label.as_str())
            .collect();
        // customers: countries, orders; orders: customers, order_items;
        // order_items: orders.
        assert_eq!(
            labels,
            ["countries", "orders", "customers", "order_items", "orders"]
        );
    }

    #[test]
    fn only_tables_in_scope_are_joined() {
        let of_orders: &[&str] = &[
            "customers c ON c.id = o.customer_id",
            "order_items oi ON oi.order_id = o.id",
        ];
        for (sql, expected) in [
            (
                "SELECT * FROM cats k WHERE id IN (SELECT 1 FROM orders o JOIN |)",
                of_orders,
            ),
            (
                "SELECT * FROM orders o JOIN cats k ON k.id IS DISTINCT FROM o.id JOIN |",
                of_orders,
            ),
            (
                "SELECT * FROM orders o JOIN (SELECT * FROM cats c JOIN |) x",
                &[],
            ),
            ("SELECT (SELECT 1 FROM cats c JOIN |) FROM orders o", &[]),
            ("SELECT * FROM (SELECT * FROM orders) s JOIN |", &[]),
            (
                "SELECT * FROM orders o UNION SELECT * FROM cats c JOIN |",
                &[],
            ),
            (
                "SELECT * FROM cats c JOIN | UNION SELECT * FROM orders o",
                &[],
            ),
            ("SELECT * FROM cats c JOIN | JOIN orders o ON true", &[]),
            (
                "WITH orders AS (SELECT 1) SELECT * FROM orders o JOIN |",
                &[],
            ),
        ] {
            assert_eq!(inserts(&at(sql)), expected, "{sql}");
        }
    }

    /// `JOIN` binds tighter than the comma: PostgreSQL, MySQL and SQL Server
    /// refuse a condition that names a table before it.
    #[test]
    fn a_comma_starts_a_new_join_scope() {
        for (sql, expected) in [
            ("SELECT * FROM orders o, cats c JOIN |", &[][..]),
            ("SELECT * FROM orders o, cats c JOIN customers x ON |", &[]),
            (
                "SELECT * FROM cats c, orders o JOIN |",
                // Aliases before the comma are still taken.
                &[
                    "customers c2 ON c2.id = o.customer_id",
                    "order_items oi ON oi.order_id = o.id",
                ],
            ),
            (
                "SELECT * FROM countries n, orders o JOIN customers c ON |",
                &["c.id = o.customer_id"],
            ),
            // Commas in parentheses separate something else.
            (
                "SELECT * FROM orders o JOIN cats k ON k.id IN (1, 2) JOIN |",
                &[
                    "customers c ON c.id = o.customer_id",
                    "order_items oi ON oi.order_id = o.id",
                ],
            ),
        ] {
            assert_eq!(inserts(&at(sql)), expected, "{sql}");
        }
    }

    #[test]
    fn a_derived_table_is_not_the_table_of_that_name() {
        for sql in [
            "SELECT * FROM (SELECT 1 AS id) orders JOIN |",
            "SELECT * FROM (SELECT 1 AS id) AS orders JOIN |",
            "SELECT * FROM (SELECT 1 AS id) orders JOIN customers c ON |",
            "SELECT * FROM (SELECT 1 AS id) AS orders JOIN customers c ON |",
        ] {
            assert!(inserts(&at(sql)).is_empty(), "{sql}");
        }
    }

    #[test]
    fn an_updated_table_is_joined_on_mysql() {
        let update = |sql: &str| {
            let c = at_in(sql, Dialect::MySql, &shop());
            inserts(&c).join("; ")
        };
        assert_eq!(
            update("UPDATE orders o JOIN |"),
            "customers c ON c.id = o.customer_id; order_items oi ON oi.order_id = o.id"
        );
        assert_eq!(
            update("UPDATE orders o JOIN customers c ON |"),
            "c.id = o.customer_id"
        );
        // `UPDATE … FROM`: a join there cannot name the updated table.
        assert_eq!(update("UPDATE orders o SET id = 1 FROM cats c JOIN |"), "");
    }

    #[test]
    fn table_hints_are_not_aliases() {
        let joins = |sql: &str, dialect| inserts(&at_in(sql, dialect, &shop())).join("; ");
        for (dialect, hint) in [
            (Dialect::SqlServer, "WITH (NOLOCK)"),
            (Dialect::MySql, "USE INDEX (PRIMARY)"),
            (Dialect::MySql, "FORCE INDEX (PRIMARY)"),
            (Dialect::MySql, "IGNORE KEY (PRIMARY)"),
            (Dialect::Sqlite, "INDEXED BY orders_idx"),
            (Dialect::Sqlite, "NOT INDEXED"),
        ] {
            let sql = format!("SELECT * FROM orders {hint} JOIN |");
            assert_eq!(
                joins(&sql, dialect),
                "customers c ON c.id = orders.customer_id; order_items oi ON oi.order_id = orders.id",
                "{hint}"
            );
            let sql = format!("SELECT * FROM orders o JOIN customers {hint} ON |");
            assert_eq!(
                joins(&sql, dialect),
                "customers.id = o.customer_id",
                "{hint}"
            );
        }
        // Without what makes it a hint, the word is a name.
        assert_eq!(
            joins(
                "SELECT * FROM orders indexed JOIN customers c ON |",
                Dialect::Postgres
            ),
            "c.id = indexed.customer_id"
        );
    }

    #[test]
    fn no_join_inside_an_open_quote() {
        for (dialect, sql) in [
            (Dialect::Postgres, "SELECT * FROM orders o JOIN \"|"),
            (Dialect::Postgres, "SELECT * FROM orders o JOIN \"cu|"),
            (
                Dialect::Postgres,
                "SELECT * FROM orders o JOIN customers c ON \"c|",
            ),
            (Dialect::MySql, "SELECT * FROM orders o JOIN `cu|"),
            (Dialect::SqlServer, "SELECT * FROM orders o JOIN [cu|"),
        ] {
            assert!(inserts(&at_in(sql, dialect, &shop())).is_empty(), "{sql}");
        }
    }

    #[test]
    fn no_join_where_on_does_not_fit() {
        for sql in [
            "SELECT * FROM orders o CROSS JOIN |",
            "SELECT * FROM orders o NATURAL JOIN |",
            "SELECT * FROM orders o NATURAL LEFT OUTER JOIN |",
            "SELECT * FROM orders o JOIN | c ON c.id = o.customer_id",
            "SELECT * FROM orders o JOIN | \"c\" ON true",
            "SELECT * FROM orders o JOIN | AS c ON true",
            "SELECT * FROM orders o JOIN cu| ON true",
            "SELECT * FROM orders o JOIN | USING (id)",
        ] {
            assert!(inserts(&at(sql)).is_empty(), "{sql}");
        }
        for sql in [
            "SELECT * FROM orders o JOIN | WHERE o.id = 1",
            "SELECT * FROM orders o JOIN |\nLEFT JOIN cats c ON true",
            "SELECT * FROM orders o NATURAL JOIN cats c JOIN |",
        ] {
            assert_eq!(inserts(&at(sql)).len(), 2, "{sql}");
        }
    }

    #[test]
    fn on_offers_the_whole_condition() {
        for (sql, typed) in [
            ("SELECT * FROM orders o JOIN customers c ON |", 0),
            ("SELECT * FROM orders o LEFT JOIN customers c ON c|", 1),
        ] {
            let c = at(sql);
            assert_eq!(
                c.items[0],
                Item {
                    label: "c.id = o.customer_id".into(),
                    kind: ItemKind::Join,
                    detail: "foreign key".into(),
                    insert: "c.id = o.customer_id".into(),
                },
                "{sql}"
            );
            let end = sql.len() - 1;
            assert_eq!(c.replace, end - typed..end);
            let columns = c.items.iter().filter(|i| i.kind == ItemKind::Column);
            assert!(columns.count() > 0, "columns are still offered");
        }
        // The other direction, and a table without an alias.
        assert_eq!(
            inserts(&at("SELECT * FROM orders JOIN order_items oi ON |")),
            ["oi.order_id = orders.id"]
        );
    }

    #[test]
    fn on_covers_every_earlier_table() {
        let mut catalog = shop();
        // Orders also know the country they ship to.
        catalog
            .foreign_keys
            .push(key("orders.country_id", "countries.id"));
        let c = at_in(
            "SELECT * FROM orders o JOIN customers c ON c.id = o.customer_id \
             JOIN countries n ON |",
            Dialect::Postgres,
            &catalog,
        );
        assert_eq!(inserts(&c), ["n.id = c.country_id", "n.id = o.country_id"]);
    }

    #[test]
    fn on_after_a_derived_table_offers_nothing() {
        for sql in [
            "SELECT * FROM orders o JOIN customers c ON c.id = o.customer_id \
             JOIN (SELECT 1 AS id) x ON |",
            "WITH x AS (SELECT 1 AS id) SELECT * FROM orders o \
             JOIN customers c ON c.id = o.customer_id JOIN x ON |",
        ] {
            assert!(inserts(&at(sql)).is_empty(), "{sql}");
        }
        // Earlier derived tables do not get in the way.
        assert_eq!(
            inserts(&at(
                "SELECT * FROM orders o JOIN (SELECT 1 AS id) x ON true JOIN customers c ON |"
            )),
            ["c.id = o.customer_id"]
        );
    }

    #[test]
    fn a_taken_alias_gets_a_number() {
        for (sql, alias) in [
            ("SELECT * FROM cats c JOIN orders o ON true JOIN cu|", "c2"),
            ("SELECT * FROM cats C JOIN orders o ON true JOIN |", "c2"),
            (
                "SELECT * FROM cats c JOIN cats c2 ON true JOIN orders o ON true JOIN |",
                "c3",
            ),
            ("SELECT * FROM c JOIN orders o ON true JOIN |", "c2"),
            ("WITH c AS (SELECT 1) SELECT * FROM orders o JOIN |", "c2"),
            (
                "SELECT * FROM (SELECT 1) c JOIN orders o ON true JOIN |",
                "c2",
            ),
            (
                "SELECT * FROM (SELECT 1) AS c JOIN orders o ON true JOIN |",
                "c2",
            ),
            (
                "SELECT * FROM cats c WHERE EXISTS (SELECT 1 FROM orders o JOIN |)",
                "c2",
            ),
            ("SELECT * FROM orders o JOIN | JOIN cats c ON true", "c2"),
            // The name being typed takes nothing.
            ("SELECT * FROM orders o JOIN c|", "c"),
        ] {
            let expected = format!("customers {alias} ON {alias}.id = o.customer_id");
            let c = at(sql);
            assert!(
                inserts(&c).contains(&expected.as_str()),
                "{sql}: {:?}",
                inserts(&c)
            );
        }
    }

    #[test]
    fn aliases_are_never_keywords() {
        for (table, alias) in [
            ("order_items", "oi"),
            ("order_notes", "on2"),
            ("article_stores", "as2"),
            ("OrderItems", "oi"),
            ("HTTPLogs", "h"),
            ("order lines", "ol"),
            ("2024_sales", "s"),
            ("đơn_hàng", "h"),
            ("数据", "t"),
        ] {
            let mut catalog = shop();
            catalog.foreign_keys = vec![key(&format!("{table}.cat_id"), "cats.id")];
            for dialect in [
                Dialect::Postgres,
                Dialect::MySql,
                Dialect::Sqlite,
                Dialect::SqlServer,
            ] {
                let c = at_in("SELECT * FROM cats k JOIN |", dialect, &catalog);
                let found = inserts(&c);
                let on = format!(" {alias} ON {alias}.cat_id = k.id");
                assert!(found[0].ends_with(&on), "{table}: {found:?}");
            }
        }
    }

    #[test]
    fn composite_multiple_and_self_keys() {
        let mut catalog = shop();
        let mut line = key("shipments.order_id", "lines.order_id");
        line.columns.push(("line_no".into(), "no".into()));
        catalog.foreign_keys = vec![
            line,
            key("orders.bill_id", "addresses.id"),
            key("orders.ship_id", "addresses.id"),
            key("employees.manager_id", "employees.id"),
        ];
        for (sql, expected) in [
            (
                "SELECT * FROM lines l JOIN |",
                &["shipments s ON s.order_id = l.order_id AND s.line_no = l.no"][..],
            ),
            (
                "SELECT * FROM shipments s JOIN lines l ON |",
                &["l.order_id = s.order_id AND l.no = s.line_no"],
            ),
            (
                "SELECT * FROM orders o JOIN |",
                &[
                    "addresses a ON a.id = o.bill_id",
                    "addresses a ON a.id = o.ship_id",
                ],
            ),
            (
                "SELECT * FROM orders o JOIN addresses a ON |",
                &["a.id = o.bill_id", "a.id = o.ship_id"],
            ),
            (
                "SELECT * FROM employees e JOIN |",
                &[
                    "employees e2 ON e2.id = e.manager_id",
                    "employees e2 ON e2.manager_id = e.id",
                ],
            ),
            (
                "SELECT * FROM employees e JOIN employees m ON |",
                &["m.id = e.manager_id", "m.manager_id = e.id"],
            ),
        ] {
            assert_eq!(
                inserts(&at_in(sql, Dialect::Postgres, &catalog)),
                expected,
                "{sql}"
            );
        }
    }

    #[test]
    fn names_are_quoted() {
        let mut catalog = shop();
        catalog.foreign_keys = vec![key("Order Lines.Group", "orders.id")];
        for (dialect, join, on) in [
            (
                Dialect::Postgres,
                r#""Order Lines" ol ON ol."Group" = o.id"#,
                r#""Order Lines"."Group" = "Big O".id"#,
            ),
            (
                Dialect::MySql,
                "`Order Lines` ol ON ol.`Group` = o.id",
                "`Order Lines`.`Group` = `Big O`.id",
            ),
            (
                Dialect::SqlServer,
                r#""Order Lines" ol ON ol."Group" = o.id"#,
                r#""Order Lines"."Group" = "Big O".id"#,
            ),
        ] {
            let q = if dialect == Dialect::MySql { '`' } else { '"' };
            let c = at_in("SELECT * FROM orders o JOIN |", dialect, &catalog);
            assert_eq!(inserts(&c), [join]);
            assert_eq!(c.items[0].label, "Order Lines", "the label is readable");
            let sql = format!("SELECT * FROM orders {q}Big O{q} JOIN {q}Order Lines{q} ON |");
            assert_eq!(inserts(&at_in(&sql, dialect, &catalog)), [on]);
        }
        // An unquoted name is repeated as typed: PostgreSQL folds `O` to `o`.
        let sql = "SELECT * FROM orders O JOIN |";
        assert_eq!(
            inserts(&at_in(sql, Dialect::Postgres, &catalog)),
            [r#""Order Lines" ol ON ol."Group" = O.id"#]
        );
    }

    #[test]
    fn other_schemas_are_qualified() {
        let mut catalog = shop();
        catalog.schemas.push(SchemaMeta {
            name: "crm".into(),
            // The same names as in `public`.
            tables: Some(vec![table("leads", &["id"]), table("orders", &["id"])]),
        });
        catalog.foreign_keys = vec![
            ForeignKeyMeta {
                target_schema: "crm".into(),
                ..key("orders.lead_id", "leads.id")
            },
            ForeignKeyMeta {
                schema: "crm".into(),
                target_schema: "crm".into(),
                ..key("orders.owner_id", "owners.id")
            },
        ];
        let complete_as = |sql: &str, schema: Option<&str>| {
            let end = sql.len();
            let c = complete_in(sql, end, Dialect::Postgres, &catalog, schema);
            inserts(&c)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        for (sql, schema, expected) in [
            (
                "SELECT * FROM orders o JOIN ",
                None,
                "crm.leads l ON l.id = o.lead_id",
            ),
            (
                "SELECT * FROM crm.leads l JOIN ",
                None,
                "orders o ON o.lead_id = l.id",
            ),
            (
                "SELECT * FROM crm.orders o JOIN ",
                None,
                "crm.owners o2 ON o2.id = o.owner_id",
            ),
            // A console that works in `crm`.
            (
                "SELECT * FROM orders o JOIN ",
                Some("crm"),
                "owners o2 ON o2.id = o.owner_id",
            ),
            (
                "SELECT * FROM leads l JOIN ",
                Some("crm"),
                "public.orders o ON o.lead_id = l.id",
            ),
            (
                "SELECT * FROM orders o JOIN crm.leads l ON ",
                None,
                "l.id = o.lead_id",
            ),
        ] {
            assert_eq!(complete_as(sql, schema), [expected], "{sql} in {schema:?}");
        }
        // `crm.orders` is not the table the key belongs to.
        let sql = "SELECT * FROM crm.orders o JOIN crm.leads l ON ";
        assert!(complete_as(sql, None).is_empty());

        // The plain name would mean the common table expression.
        assert_eq!(
            inserts(&at(
                "WITH customers AS (SELECT 1) SELECT * FROM orders o JOIN cu|"
            )),
            ["public.customers c ON c.id = o.customer_id"]
        );
    }

    #[test]
    fn names_match_by_dialect() {
        let sql = "SELECT * FROM ORDERS o JOIN |";
        let join = "customers c ON c.id = o.customer_id";
        for dialect in [
            Dialect::Postgres,
            Dialect::MySql,
            Dialect::Sqlite,
            Dialect::SqlServer,
        ] {
            let c = at_in(sql, dialect, &shop());
            assert!(inserts(&c).contains(&join), "{dialect:?}");
        }

        // SQLite reports a key as it was typed: `REFERENCES Customers`.
        let mut catalog = shop();
        catalog.foreign_keys = vec![key("orders.customer_id", "Customers.id")];
        let sql = "SELECT * FROM customers c JOIN |";
        for (dialect, found) in [
            (Dialect::Sqlite, 1),
            (Dialect::MySql, 1),
            // There `Customers` is another table.
            (Dialect::Postgres, 0),
        ] {
            let c = at_in(sql, dialect, &catalog);
            assert_eq!(inserts(&c).len(), found, "{dialect:?}");
        }
    }

    #[test]
    fn long_conditions_are_shortened_in_the_middle() {
        let long = "the_customer_this_order_was_finally_delivered_to";
        let mut catalog = shop();
        catalog.foreign_keys = vec![
            key(&format!("orders.{long}_id"), "customers.id"),
            key(&format!("orders.{long}_no"), "customers.id"),
        ];
        for (sql, prefix) in [
            ("SELECT * FROM orders o JOIN |", "customers c ON "),
            ("SELECT * FROM orders o JOIN customers c ON |", ""),
        ] {
            let c = at_in(sql, Dialect::Postgres, &catalog);
            let shown = |i: &Item| match prefix {
                "" => i.label.clone(),
                _ => i.detail.clone(),
            };
            assert_eq!(
                inserts(&c),
                [
                    format!("{prefix}c.id = o.{long}_id"),
                    format!("{prefix}c.id = o.{long}_no")
                ]
            );
            // Both ends stay, so the two are still told apart.
            for (item, end) in c.items.iter().zip(["_id", "_no"]) {
                let text = shown(item);
                assert!(text.chars().count() <= MAX_SHOWN, "{text}");
                assert!(
                    text.contains("c.id = o.the_") && text.contains('…'),
                    "{text}"
                );
                assert!(text.ends_with(end), "{text}");
            }
        }
        assert_eq!(shorten("đơn_hàng_số", 5), "đơ…số");
        assert_eq!(shorten("short", 5), "short");
    }

    #[test]
    fn join_inserts_table_alias_and_condition() {
        for join in [
            "JOIN",
            "INNER JOIN",
            "LEFT JOIN",
            "RIGHT JOIN",
            "FULL OUTER JOIN",
        ] {
            let c = at(&format!("SELECT * FROM orders o {join} |"));
            let item = c.items.iter().find(|i| i.insert.contains("customers c"));
            assert_eq!(
                item,
                Some(&Item {
                    label: "customers".into(),
                    kind: ItemKind::Join,
                    detail: "ON c.id = o.customer_id".into(),
                    insert: "customers c ON c.id = o.customer_id".into(),
                }),
                "{join}"
            );
        }
        // Without an alias the table's own name is used.
        assert!(
            inserts(&at("SELECT * FROM orders JOIN |"))
                .contains(&"customers c ON c.id = orders.customer_id")
        );
    }

    fn row(constraint: &str, from: (&str, &str), to: (&str, &str)) -> ForeignKeyColumn {
        ForeignKeyColumn {
            constraint: constraint.into(),
            table: from.0.into(),
            column: from.1.into(),
            target_schema: "public".into(),
            target_table: to.0.into(),
            target_column: to.1.into(),
        }
    }

    #[test]
    fn groups_rows_into_foreign_keys() {
        let keys = ForeignKeyMeta::group(
            "public",
            [
                row("line_fk", ("shipments", "line_no"), ("lines", "no")),
                row("line_fk", ("shipments", "order_id"), ("lines", "order_id")),
                // The same name on another table is another key.
                row("line_fk", ("returns", "line_id"), ("lines", "id")),
                // SQLite: the target table does not exist.
                row("broken", ("shipments", "x"), ("gone", "")),
                // Declared twice.
                row("again", ("returns", "line_id"), ("lines", "id")),
            ],
        );
        let found: Vec<_> = keys
            .iter()
            .map(|k| (k.name.as_str(), k.table.as_str(), k.columns.clone()))
            .collect();
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            found,
            [
                (
                    "line_fk",
                    "shipments",
                    vec![pair("line_no", "no"), pair("order_id", "order_id")]
                ),
                ("line_fk", "returns", vec![pair("line_id", "id")]),
            ]
        );
        assert!(keys.iter().all(|k| k.schema == "public"));
    }
}
