//! Dropdowns, one look across the app:
//!
//! - choosing from a fixed list: gpui-kit `Select`;
//! - a text field with suggestions ([`input`], [`field`]): the chevron sits
//!   inside the box, so it looks like a `Select`, but anything can still be
//!   typed (a new table name, an unusual value);
//! - a button that picks a value ([`menu_button`]): outlined, with a caret;
//! - an action menu (Copy, Export, Tools): a ghost button with a caret.
//!
//! The suggestions (databases, schemas, tables, types, sizes) are built when
//! the menu opens, so they are current and can start loading what is missing.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable, Sizable as _, Size, StyleSized as _, h_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::search_menu::{Checked, OnPick, SearchList};
use crate::tools::ToolContext;

/// Tallest a dropdown list gets before it scrolls.
pub const MENU_MAX_HEIGHT: f32 = 360.;

/// Width of a database / schema picker.
pub const TOOLBAR_SELECT_WIDTH: f32 = 180.;

/// Width of a short choice list (format, preset, operator…).
pub const SELECT_SHORT_WIDTH: f32 = 150.;

/// Width of a choice list with long entries (objects, providers, scopes).
pub const SELECT_WIDE_WIDTH: f32 = 260.;

/// A choice list (fixed values): every dropdown of this kind is built here, so
/// they share size, cursor and the search box.
pub fn select<D>(state: &Entity<SelectState<D>>) -> Select<D>
where
    D: gpui_kit::component::select::SelectDelegate + 'static,
    <D::Item as gpui_kit::component::select::SelectItem>::Value: PartialEq + Clone,
{
    Select::new(state).cursor_pointer().small()
}

/// The chevron inside a text box that opens its suggestions.
pub fn chevron_button(id: impl Into<ElementId>, tooltip: &'static str) -> Button {
    Button::new(id)
        .cursor_pointer()
        .xsmall()
        .ghost()
        .icon(IconName::ChevronDown)
        .tooltip(tooltip)
}

/// A menu of actions (Copy, Export, Tools, File…): a ghost button with an
/// icon, a label and a caret. For picking a value use [`menu_button`].
pub fn action_menu(
    id: impl Into<ElementId>,
    icon: impl Into<gpui_kit::component::Icon>,
    label: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .cursor_pointer()
        .small()
        .ghost()
        .icon(icon)
        .label(label)
        .dropdown_caret(true)
}

/// What a pick menu shows when it opens.
pub enum Options {
    /// Values to choose from, with the label shown for each.
    Ready(Vec<(String, String)>),
    /// Still loading (e.g. a schema's tables): open it again in a moment.
    Loading,
    /// Nothing to offer, and why (shown as a disabled line).
    Unavailable(String),
}

impl Options {
    /// Values shown as they are.
    pub fn plain<I, S>(values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::Ready(
            values
                .into_iter()
                .map(|v| {
                    let v = v.into();
                    (v.clone(), v)
                })
                .collect(),
        )
    }
}

/// Builds the options when the menu opens.
pub type Source = Rc<dyn Fn(&mut App) -> Options>;

/// How a picked value goes into the field.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The value replaces the text.
    Replace,
    /// The text is a comma-separated list: the value is added, or removed
    /// when already there.
    Toggle,
}

/// Values of a comma-separated list, trimmed, empty ones dropped.
pub fn list_items(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `text` with `value` added to its comma-separated list, or removed if it
/// is already there.
pub fn toggle_item(text: &str, value: &str) -> String {
    let mut items = list_items(text);
    match items.iter().position(|v| v == value) {
        Some(ix) => {
            items.remove(ix);
        }
        None => items.push(value.to_owned()),
    }
    items.join(", ")
}

fn chevron(
    id: impl Into<ElementId>,
    input: &Entity<InputState>,
    tooltip: &'static str,
    source: Source,
    mode: Mode,
) -> impl IntoElement {
    let id = id.into();
    let checked: Checked = {
        let input = input.clone();
        Rc::new(move |value, cx| {
            let text = input.read(cx).value();
            match mode {
                Mode::Replace => value == text.trim(),
                Mode::Toggle => list_items(&text).iter().any(|v| v == value),
            }
        })
    };
    let on_pick: OnPick = {
        let input = input.clone();
        Rc::new(move |value, window, cx| {
            input.update(cx, |i, cx| {
                let text = match mode {
                    Mode::Replace => value.to_owned(),
                    Mode::Toggle => toggle_item(&i.value(), value),
                };
                i.set_value(text, window, cx);
                // set_value is silent; views that regenerate on typing
                // (SQL previews) must hear it too.
                cx.emit(InputEvent::Change);
            });
        })
    };
    search_popover(
        id.clone(),
        chevron_button(id, tooltip),
        source,
        checked,
        on_pick,
        mode == Mode::Toggle,
    )
    .anchor(Anchor::TopRight)
}

/// A button that opens a searchable list of options. `checked` marks the
/// current value(s); `on_pick` gets the picked value. `keep_open`: the list
/// stays open after a pick.
pub fn search_popover<T>(
    id: impl Into<ElementId>,
    trigger: T,
    source: Source,
    checked: Checked,
    on_pick: OnPick,
    keep_open: bool,
) -> Popover
where
    T: Selectable + IntoElement + 'static,
{
    let id: ElementId = id.into();
    let key = ElementId::from((id.clone(), "list"));
    Popover::new(ElementId::from((id, "popover")))
        .p_1()
        .trigger(trigger)
        .content(move |state, window, cx| {
            let popover = cx.entity();
            let list = window.use_keyed_state(key.clone(), cx, |window, cx| {
                SearchList::new(source.clone(), checked.clone(), on_pick.clone(), window, cx)
            });
            list.update(cx, |l, _| {
                l.source = source.clone();
                l.checked = checked.clone();
                l.on_pick = on_pick.clone();
                l.popover = Some(popover);
                l.keep_open = keep_open;
            });
            let _ = state;
            list
        })
}

/// A value picker: an outlined button showing `label`, with a searchable list
/// of `options` (`(value, label)`; `current` is checked) under it.
pub fn value_menu(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    options: Source,
    current: Option<String>,
    on_pick: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> Popover {
    let id: ElementId = id.into();
    let checked: Checked = Rc::new(move |value, _| current.as_deref() == Some(value));
    search_popover(
        id.clone(),
        menu_button(id, label),
        options,
        checked,
        Rc::new(on_pick),
        false,
    )
    .trigger_style(StyleRefinement::default().w_full())
}

/// Fixed `(value, label)` options for [`value_menu`].
pub fn options_of(values: Vec<(String, String)>) -> Source {
    Rc::new(move |_| Options::Ready(values.clone()))
}

/// A text input with suggestions: the chevron is inside the box.
pub fn input(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    tooltip: &'static str,
    source: Source,
) -> Input {
    Input::new(state)
        .small()
        .suffix(chevron(id, state, tooltip, source, Mode::Replace))
}

/// Like [`input`] for a comma-separated list: each pick adds or removes one
/// value (checked when already in the list).
pub fn input_multi(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    tooltip: &'static str,
    source: Source,
) -> Input {
    Input::new(state)
        .small()
        .suffix(chevron(id, state, tooltip, source, Mode::Toggle))
}

/// [`input`] at a fixed width.
pub fn field(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    width: f32,
    tooltip: &'static str,
    source: Source,
) -> Div {
    div().w(px(width)).child(input(id, state, tooltip, source))
}

/// A real dropdown over a text state: shows the current value on an outlined
/// button (nothing to type), and the value is picked from a searchable list.
/// Use [`field`] instead where a value outside the list is allowed.
pub fn dropdown(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    width: f32,
    tooltip: &'static str,
    source: Source,
    cx: &App,
) -> Div {
    dropdown_empty(id, state, width, tooltip, source, "(default)", cx)
}

/// [`dropdown`] with the text shown while the value is empty.
pub fn dropdown_empty(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    width: f32,
    tooltip: &'static str,
    source: Source,
    empty: &'static str,
    cx: &App,
) -> Div {
    let id: ElementId = id.into();
    let current = state.read(cx).value().trim().to_owned();
    let label = if current.is_empty() {
        SharedString::from(empty)
    } else {
        SharedString::from(current.clone())
    };
    let checked: Checked = {
        let state = state.clone();
        Rc::new(move |value, cx| value == state.read(cx).value().trim())
    };
    let on_pick: OnPick = {
        let state = state.clone();
        Rc::new(move |value, window, cx| {
            state.update(cx, |i, cx| {
                i.set_value(value.to_owned(), window, cx);
                // set_value is silent; views that react to the change must hear it.
                cx.emit(InputEvent::Change);
            });
            // The button shows the value: redraw the view that owns it.
            window.refresh();
        })
    };
    // A value outside the list (an introspected `varchar(120)`) stays pickable.
    let source: Source = {
        let state = state.clone();
        Rc::new(move |cx| {
            let current = state.read(cx).value().trim().to_owned();
            match source(cx) {
                Options::Ready(mut items)
                    if !current.is_empty() && !items.iter().any(|(v, _)| *v == current) =>
                {
                    items.insert(0, (current.clone(), current));
                    Options::Ready(items)
                }
                other => other,
            }
        })
    };
    let trigger = menu_button(id.clone(), label).tooltip(tooltip);
    div().w(px(width)).child(
        search_popover(id, trigger, source, checked, on_pick, false)
            .trigger_style(StyleRefinement::default().w_full()),
    )
}

/// The closed face of every value dropdown. It is drawn exactly like a
/// [`Select`] (input background and border, left-aligned text, muted caret on
/// the right, ring while open), so a `Select` and a popover picker look the same.
#[derive(IntoElement)]
pub struct PickTrigger {
    id: ElementId,
    label: SharedString,
    tooltip: Option<SharedString>,
    open: bool,
}

impl PickTrigger {
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }
}

impl Selectable for PickTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for PickTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (bg, fg, border, ring, muted) = (
            theme.input_background(),
            theme.foreground,
            theme.input,
            theme.ring,
            theme.muted_foreground,
        );
        let radius = theme.radius;
        h_flex()
            .id(self.id)
            .w_full()
            .items_center()
            .justify_between()
            .gap_1()
            .border_1()
            .bg(bg)
            .text_color(fg)
            .border_color(if self.open { ring } else { border })
            .rounded(radius)
            .input_size(Size::Small)
            .input_text_size(Size::Small)
            .cursor_pointer()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .truncate()
                    .child(self.label),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .with_size(Size::Small)
                    .text_color(muted),
            )
            // No tooltip while the list is open: it would cover the search box.
            .when_some(self.tooltip.filter(|_| !self.open), |this, tip| {
                this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .test_support()
    }
}

/// A trigger that opens a menu of values and shows the current one: the same
/// face as a [`Select`].
pub fn menu_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> PickTrigger {
    PickTrigger {
        id: id.into(),
        label: label.into(),
        tooltip: None,
        open: false,
    }
}

/// Fixed choices, e.g. batch sizes.
pub fn fixed(values: &'static [&'static str]) -> Source {
    Rc::new(move |_| Options::plain(values.iter().copied()))
}

/// Fixed choices with labels: `(value, label)`.
pub fn labeled(values: &'static [(&'static str, &'static str)]) -> Source {
    Rc::new(move |_| {
        Options::Ready(
            values
                .iter()
                .map(|(v, l)| ((*v).to_owned(), (*l).to_owned()))
                .collect(),
        )
    })
}

/// Databases of the current connection.
pub fn databases(ctx: &ToolContext) -> Source {
    let databases = ctx.databases.clone();
    Rc::new(move |cx| {
        let names = databases.read(cx).names().to_vec();
        if names.is_empty() {
            Options::Unavailable("This connection lists no databases".into())
        } else {
            Options::plain(names)
        }
    })
}

/// Schemas of `database` (the input's current text; empty = default).
pub fn schemas(ctx: &ToolContext, database: Option<Entity<InputState>>) -> Source {
    let databases = ctx.databases.clone();
    Rc::new(move |cx| {
        let db = database
            .as_ref()
            .map(|d| d.read(cx).value().trim().to_owned())
            .filter(|d| !d.is_empty());
        let meta = databases.update(cx, |d, cx| d.metadata(db.as_deref(), cx));
        let catalog = meta.read(cx).catalog();
        if catalog.schemas.is_empty() {
            return Options::Loading;
        }
        // The user's schemas first, the system ones at the end.
        let mut names: Vec<String> = catalog.schemas.iter().map(|s| s.name.clone()).collect();
        names.sort_by_key(|n| is_system_schema(n));
        Options::plain(names)
    })
}

/// Tables (and views, marked) of `schema` in `database`, both read from
/// inputs; loads the schema on first open.
pub fn tables(
    ctx: &ToolContext,
    database: Option<Entity<InputState>>,
    schema: Entity<InputState>,
) -> Source {
    let databases = ctx.databases.clone();
    Rc::new(move |cx| {
        let db = database
            .as_ref()
            .map(|d| d.read(cx).value().trim().to_owned())
            .filter(|d| !d.is_empty());
        let schema = schema.read(cx).value().trim().to_owned();
        table_options(&databases, db, schema, cx)
    })
}

/// Tables of a known `schema` in `database` (`None` = the default one).
pub fn tables_of(ctx: &ToolContext, database: Option<String>, schema: String) -> Source {
    let databases = ctx.databases.clone();
    Rc::new(move |cx| table_options(&databases, database.clone(), schema.clone(), cx))
}

fn table_options(
    databases: &Entity<crate::databases::Databases>,
    db: Option<String>,
    schema: String,
    cx: &mut App,
) -> Options {
    let meta = databases.update(cx, |d, cx| d.metadata(db.as_deref(), cx));
    let catalog = meta.read(cx).catalog();
    let name = if schema.is_empty() {
        catalog.default_schema.clone().unwrap_or_default()
    } else {
        schema
    };
    if let Some(error) = meta.read(cx).error(&name) {
        tracing::info!("tables of {name}: {error}");
        return Options::Unavailable("Could not load this schema's tables".into());
    }
    match catalog.schema(&name).map(|s| s.tables.clone()) {
        Some(Some(tables)) => Options::Ready(
            tables
                .into_iter()
                .map(|t| {
                    let label = if t.view {
                        format!("{}  (view)", t.name)
                    } else {
                        t.name.clone()
                    };
                    (t.name, label)
                })
                .collect(),
        ),
        Some(None) => {
            meta.update(cx, |m, cx| m.ensure_schema(&name, cx));
            Options::Loading
        }
        None if catalog.schemas.is_empty() => Options::Loading,
        None => Options::Unavailable("Unknown schema: pick one first".into()),
    }
}

/// Columns of `table` (read from an input) in `schema` / `database`.
pub fn columns(
    ctx: &ToolContext,
    database: Option<Entity<InputState>>,
    schema: Entity<InputState>,
    table: Entity<InputState>,
) -> Source {
    let databases = ctx.databases.clone();
    Rc::new(move |cx| {
        let db = database
            .as_ref()
            .map(|d| d.read(cx).value().trim().to_owned())
            .filter(|d| !d.is_empty());
        let table_name = table.read(cx).value().trim().to_owned();
        if table_name.is_empty() {
            return Options::Unavailable("Pick the target table first".into());
        }
        let schema = schema.read(cx).value().trim().to_owned();
        match table_options(&databases, db.clone(), schema.clone(), cx) {
            Options::Ready(_) => {}
            other => return other,
        }
        let meta = databases.update(cx, |d, cx| d.metadata(db.as_deref(), cx));
        let catalog = meta.read(cx).catalog();
        let name = if schema.is_empty() {
            catalog.default_schema.clone().unwrap_or_default()
        } else {
            schema
        };
        let columns = catalog
            .schema(&name)
            .and_then(|s| s.tables.as_ref())
            .and_then(|ts| ts.iter().find(|t| t.name == table_name))
            .map(|t| t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>());
        match columns {
            Some(cols) => Options::plain(cols),
            None => Options::Unavailable("Unknown table: it may be new (Create new table)".into()),
        }
    })
}

/// Batch sizes offered by the data tools.
pub const BATCH_SIZES: &[&str] = &["100", "500", "1000", "5000", "10000"];
/// Parallel workers offered by Data Transfer.
pub const PARALLEL: &[&str] = &["1", "2", "4", "8"];
/// Row limits offered by the Query Builder.
pub const LIMITS: &[&str] = &["10", "100", "1000", "10000"];
/// CSV delimiters (`\\t` is how the Export panel spells a tab).
pub const DELIMITERS: &[(&str, &str)] = &[
    (",", ",   comma"),
    (";", ";   semicolon (Excel in many locales)"),
    ("\\t", "\\t  tab"),
    ("|", "|   pipe"),
];
/// How NULL is written in delimited exports.
pub const NULL_TEXTS: &[(&str, &str)] = &[
    ("", "(empty)"),
    ("NULL", "NULL"),
    ("\\N", "\\N  (PostgreSQL COPY / MySQL LOAD DATA)"),
];

/// T-SQL has its own names (`bit`, `datetime2`, `varbinary`): the generic list
/// would offer types the server refuses, such as BOOLEAN.
pub const SQL_SERVER_TYPES: &[&str] = &[
    // Numbers
    "tinyint",
    "smallint",
    "int",
    "bigint",
    "decimal(12,2)",
    "numeric(12,2)",
    "money",
    "real",
    "float",
    "bit",
    // Text
    "nvarchar(255)",
    "nvarchar(max)",
    "varchar(255)",
    "varchar(max)",
    "nchar(1)",
    "char(1)",
    // Date and time
    "date",
    "time",
    "datetime2",
    "datetime",
    "smalldatetime",
    "datetimeoffset",
    // Other
    "uniqueidentifier",
    "varbinary(255)",
    "varbinary(max)",
    "binary(16)",
    "rowversion",
    "xml",
    "sql_variant",
];

/// Common column types of `dialect`, for the Table Designer.
pub fn column_types(dialect: rowlens_sql::Dialect) -> Source {
    use rowlens_sql::Dialect;
    let types: &'static [&'static str] = match dialect {
        Dialect::Postgres => &[
            // Numbers
            "smallint",
            "integer",
            "bigint",
            "smallserial",
            "serial",
            "bigserial",
            "numeric(12,2)",
            "decimal(12,2)",
            "real",
            "double precision",
            "money",
            // Text
            "text",
            "varchar(255)",
            "char(1)",
            "citext",
            "name",
            // Date and time
            "date",
            "time",
            "time with time zone",
            "timestamp",
            "timestamp with time zone",
            "timestamptz",
            "interval",
            // Other
            "boolean",
            "uuid",
            "json",
            "jsonb",
            "xml",
            "bytea",
            "bit(8)",
            "bit varying(64)",
            "inet",
            "cidr",
            "macaddr",
            "tsvector",
            "tsquery",
            "hstore",
            "point",
            "box",
            "circle",
            "polygon",
            "int4range",
            "int8range",
            "numrange",
            "daterange",
            "tstzrange",
            // Arrays of the common ones
            "text[]",
            "integer[]",
            "bigint[]",
            "uuid[]",
            "jsonb[]",
        ],
        Dialect::MySql => &[
            // Numbers
            "TINYINT",
            "SMALLINT",
            "MEDIUMINT",
            "INT",
            "BIGINT",
            "INT UNSIGNED",
            "BIGINT UNSIGNED",
            "DECIMAL(12,2)",
            "NUMERIC(12,2)",
            "FLOAT",
            "DOUBLE",
            "BIT(1)",
            "TINYINT(1)",
            "BOOLEAN",
            // Text
            "CHAR(1)",
            "VARCHAR(255)",
            "TINYTEXT",
            "TEXT",
            "MEDIUMTEXT",
            "LONGTEXT",
            "ENUM('a','b')",
            "SET('a','b')",
            // Binary
            "BINARY(16)",
            "VARBINARY(255)",
            "TINYBLOB",
            "BLOB",
            "MEDIUMBLOB",
            "LONGBLOB",
            // Date and time
            "DATE",
            "TIME",
            "DATETIME",
            "DATETIME(6)",
            "TIMESTAMP",
            "TIMESTAMP(6)",
            "YEAR",
            // Other
            "JSON",
            "GEOMETRY",
            "POINT",
            "LINESTRING",
            "POLYGON",
        ],
        Dialect::SqlServer => SQL_SERVER_TYPES,
        _ => &[
            "INTEGER",
            "BIGINT",
            "SMALLINT",
            "TINYINT",
            "REAL",
            "DOUBLE",
            "FLOAT",
            "NUMERIC",
            "DECIMAL(10,2)",
            "BOOLEAN",
            "TEXT",
            "VARCHAR(255)",
            "CHAR(1)",
            "CLOB",
            "BLOB",
            "DATE",
            "TIME",
            "DATETIME",
            "TIMESTAMP",
            "JSON",
        ],
    };
    fixed(types)
}

/// Schemas the server keeps for itself: listed after the user's own.
pub fn is_system_schema(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("pg_")
        || matches!(
            n.as_str(),
            "information_schema" | "mysql" | "performance_schema" | "sys"
        )
}

#[cfg(test)]
mod tests {
    use super::is_system_schema;

    #[test]
    fn toggling_a_list_item() {
        use super::toggle_item;
        assert_eq!(toggle_item("", "a"), "a");
        assert_eq!(toggle_item("a", "b"), "a, b");
        assert_eq!(toggle_item("a, b", "a"), "b");
        assert_eq!(toggle_item(" a ,, b ", "c"), "a, b, c");
    }

    #[test]
    fn system_schemas_are_recognised() {
        for s in [
            "pg_catalog",
            "pg_toast",
            "information_schema",
            "mysql",
            "sys",
        ] {
            assert!(is_system_schema(s), "{s}");
        }
        for s in ["public", "sales", "rowlens_test", "system_logs"] {
            assert!(!is_system_schema(s), "{s}");
        }
    }
}
