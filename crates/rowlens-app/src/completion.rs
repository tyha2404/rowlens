//! Code completion for the SQL editors, backed by the metadata cache.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt as _};
use gpui_kit::*;
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    TextEdit,
};
use rowlens_sql::ItemKind;

use crate::metadata::Metadata;

/// What a console completes against; the console swaps it when it
/// switches database.
pub struct CompletionTarget {
    pub metadata: Entity<Metadata>,
    /// Schema for unqualified names when it differs from the cache's
    /// default (a MySQL console using another database).
    pub default_schema: Option<String>,
}

pub struct SqlCompletion {
    target: Rc<RefCell<CompletionTarget>>,
    /// SQL completed as if it came before the text (e.g.
    /// `SELECT * FROM t `), so a clause box gets the table's columns.
    prefix: String,
    /// Clause keyword the box stands for (`WHERE`), added after `prefix`
    /// unless the user typed it.
    clause: &'static str,
    /// Whether snippets are offered (not in a clause box).
    snippets: bool,
}

impl SqlCompletion {
    pub fn new(target: Rc<RefCell<CompletionTarget>>) -> Self {
        Self {
            target,
            prefix: String::new(),
            clause: "",
            snippets: true,
        }
    }

    /// Complete a clause box: its text follows `prefix` and `clause`
    /// (typing the keyword itself is optional).
    pub fn clause(
        target: Rc<RefCell<CompletionTarget>>,
        prefix: String,
        clause: &'static str,
    ) -> Self {
        Self {
            target,
            prefix,
            clause,
            snippets: false,
        }
    }
}

impl CompletionProvider for SqlCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _trigger: CompletionContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let (metadata, default_schema) = {
            let target = self.target.borrow();
            (target.metadata.clone(), target.default_schema.clone())
        };
        let (catalog, dialect) = {
            let meta = metadata.read(cx);
            // SQL keywords and tables do not complete JSON or Redis commands.
            if !meta.is_sql() {
                return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
            }
            (meta.catalog(), meta.dialect())
        };
        let typed_text = text.to_string();
        let typed_clause = starts_with_words(&typed_text, self.clause);
        let prefix = if self.clause.is_empty() || typed_clause {
            self.prefix.clone()
        } else {
            format!("{}{} ", self.prefix, self.clause)
        };
        let shift = prefix.len();
        let sql = format!("{prefix}{typed_text}");
        let mut result = rowlens_sql::complete_in(
            &sql,
            offset + shift,
            dialect,
            &catalog,
            default_schema.as_deref(),
        );
        // Back to the box's own text.
        result.replace =
            result.replace.start.saturating_sub(shift)..result.replace.end.saturating_sub(shift);
        let sql = typed_text;
        if !result.missing_schemas.is_empty() {
            // Fetch them now; the next keystroke shows their objects.
            metadata.update(cx, |m, cx| {
                for schema in &result.missing_schemas {
                    m.ensure_schema(schema, cx);
                }
            });
        }

        let range = lsp_types::Range {
            start: text.offset_to_position(result.replace.start),
            end: text.offset_to_position(result.replace.end),
        };
        let typed = sql
            .get(result.replace.clone())
            .unwrap_or_default()
            .to_string();
        let snippet_items: Vec<CompletionItem> = if !self.snippets || typed.trim().is_empty() {
            Vec::new()
        } else {
            snippets()
                .completions(&typed)
                .into_iter()
                .map(|s| CompletionItem {
                    kind: Some(CompletionItemKind::SNIPPET),
                    detail: Some(s.description.clone()),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                        range,
                        new_text: expand_snippet(&s.body),
                    })),
                    label: s.trigger.clone(),
                    ..Default::default()
                })
                .collect()
        };
        let items = snippet_items
            .into_iter()
            .chain(result.items.into_iter().map(|item| CompletionItem {
                kind: Some(match item.kind {
                    ItemKind::Join => CompletionItemKind::REFERENCE,
                    ItemKind::Column => CompletionItemKind::FIELD,
                    ItemKind::Alias => CompletionItemKind::VARIABLE,
                    ItemKind::Table => CompletionItemKind::CLASS,
                    ItemKind::View => CompletionItemKind::INTERFACE,
                    ItemKind::Schema => CompletionItemKind::MODULE,
                    ItemKind::Function => CompletionItemKind::FUNCTION,
                    ItemKind::Keyword => CompletionItemKind::KEYWORD,
                }),
                detail: Some(item.detail),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    range,
                    new_text: item.insert,
                })),
                label: item.label,
                ..Default::default()
            }))
            .collect();
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, cx: &mut App) -> bool {
        if !crate::settings::settings(cx).editor.auto_complete {
            return false;
        }
        let mut chars = new_text.chars();
        matches!(
            (chars.next(), chars.next()),
            (Some(c), None) if c.is_alphanumeric() || c == '_' || c == '.'
        )
    }
}

/// Whether `text` starts with the words of `clause` (`ORDER BY`), in any
/// case and spacing.
fn starts_with_words(text: &str, clause: &str) -> bool {
    let mut rest = text.trim_start();
    for word in clause.split_whitespace() {
        let head = rest.get(..word.len());
        let after = rest[word.len().min(rest.len())..].chars().next();
        if !head.is_some_and(|h| h.eq_ignore_ascii_case(word))
            || after.is_some_and(|c| !c.is_whitespace())
        {
            return false;
        }
        rest = rest[word.len()..].trim_start();
    }
    !clause.is_empty()
}

#[cfg(test)]
mod clause_tests {
    use super::starts_with_words;

    #[test]
    fn clause_keyword_is_optional() {
        assert!(starts_with_words("where a = 1", "WHERE"));
        assert!(starts_with_words("  Order  by id", "ORDER BY"));
        assert!(starts_with_words("WHERE", "WHERE"));
        assert!(!starts_with_words("where_col = 1", "WHERE"));
        assert!(!starts_with_words("order_id DESC", "ORDER BY"));
        assert!(!starts_with_words("a = 1", "WHERE"));
        assert!(!starts_with_words("a", ""));
    }
}

/// Built-in snippets plus the user's `snippets.toml` (read once).
fn snippets() -> &'static rowlens_config::SnippetStore {
    static STORE: std::sync::OnceLock<rowlens_config::SnippetStore> = std::sync::OnceLock::new();
    STORE.get_or_init(|| {
        rowlens_config::SnippetStore::load_or_default(
            &rowlens_config::config_dir().join("snippets.toml"),
        )
    })
}

/// Snippet body with its placeholders replaced by their default text
/// (`${1:table}` → `table`, `$0` / `$1` → nothing). The editor has no
/// tab-stop navigation, so the defaults are left to be edited.
pub fn expand_snippet(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('{') => {
                chars.next();
                let mut inner = String::new();
                let mut depth = 1;
                for c in chars.by_ref() {
                    match c {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    inner.push(c);
                }
                if let Some((_, default)) = inner.split_once(':') {
                    out.push_str(&expand_snippet(default));
                }
            }
            Some(d) if d.is_ascii_digit() => {
                while chars.peek().is_some_and(|d| d.is_ascii_digit()) {
                    chars.next();
                }
            }
            _ => out.push('$'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::expand_snippet;

    #[test]
    fn expands_placeholders_to_defaults() {
        assert_eq!(
            expand_snippet("SELECT ${1:*}\nFROM ${2:table}$0"),
            "SELECT *\nFROM table"
        );
        assert_eq!(expand_snippet("a $1 b ${2} c $$"), "a  b  c $$");
        assert_eq!(expand_snippet("x ${1:f(${2:y})}"), "x f(y)");
    }
}

/// Highlights a clause box (WHERE / ORDER BY text alone) the way the console
/// editor would: tree-sitter cannot parse a bare clause, so it parses
/// `prefix` + `clause` + the text and the styles are shifted back.
pub struct ClauseHighlighter {
    inner: gpui_kit::component::highlighter::SyntaxHighlighter,
    prefix: String,
    clause: &'static str,
    shift: usize,
}

impl ClauseHighlighter {
    pub fn factory(
        prefix: String,
        clause: &'static str,
    ) -> gpui_kit::component::input::InputHighlighterFactory {
        Rc::new(move |language| {
            Some(Box::new(ClauseHighlighter {
                inner: gpui_kit::component::highlighter::SyntaxHighlighter::new(language),
                prefix: prefix.clone(),
                clause,
                shift: 0,
            })
                as Box<dyn gpui_kit::component::input::InputHighlighter>)
        })
    }
}

impl gpui_kit::component::input::InputHighlighter for ClauseHighlighter {
    fn language(&self) -> SharedString {
        "sql".into()
    }

    fn update(
        &mut self,
        _edit: Option<gpui_kit::component::input::InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<gpui_kit::component::input::EditorState>,
    ) {
        // One short line: a full reparse is cheap.
        let typed = text.to_string();
        let prefix = if starts_with_words(&typed, self.clause) {
            self.prefix.clone()
        } else {
            format!("{}{} ", self.prefix, self.clause)
        };
        self.shift = prefix.len();
        let full = Rope::from(format!("{prefix}{typed}").as_str());
        self.inner.update(None, &full, None);
    }

    fn styles(
        &self,
        range: &std::ops::Range<usize>,
        resolver: &dyn gpui_kit::component::input::HighlightStyleResolver,
    ) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
        let shifted = range.start + self.shift..range.end + self.shift;
        self.inner
            .styles(&shifted, resolver)
            .into_iter()
            .filter_map(|(r, style)| {
                let start = r.start.max(shifted.start) - self.shift;
                let end = r.end.min(shifted.end).saturating_sub(self.shift);
                (start < end).then_some((start..end, style))
            })
            .collect()
    }

    fn fold_ranges(&self, _text: &Rope) -> Vec<gpui_kit::component::input::FoldRange> {
        Vec::new()
    }
}

/// Highlight `sql` with an existing `SyntaxHighlighter` and return `(text, styles)`
/// suitable for caching and passing to `StyledText::new(text).with_highlights(styles)`.
pub fn highlight_sql_with(
    highlighter: &mut gpui_kit::component::highlighter::SyntaxHighlighter,
    sql: impl Into<SharedString>,
    theme: &gpui_kit::component::highlighter::HighlightTheme,
) -> (SharedString, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    let sql: SharedString = sql.into();
    highlighter.update(None, &Rope::from(sql.as_ref()), None);
    let styles = highlighter
        .styles(&(0..sql.len()), theme)
        .into_iter()
        .filter(|(r, style)| !r.is_empty() && *style != HighlightStyle::default())
        .collect::<Vec<_>>();
    (sql, styles)
}
