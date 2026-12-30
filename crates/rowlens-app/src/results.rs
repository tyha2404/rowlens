//! Bottom panel of a console: an "Output" log of every statement run, and
//! one result grid per statement that returned rows — with filter, sort,
//! copy, export and a value viewer.

use crate::pointer::PointerExt as _;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Size as ComponentSize;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::table::{
    Column as TableColumn, ColumnSort, DataTable, TableDelegate, TableEvent, TableSelection,
    TableState,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, FocusableExt as _, Icon, IndexPath, Selectable as _,
    Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::{Column, DriverKind, Error, QueryEvent, Row, Value};
use rowlens_drivers::explain::PlanNode;
use rowlens_export::{Format, Options};
use rowlens_sql::Dialect;

use crate::column_filter::ColumnFilterEditor;
use crate::connection_manager::Choice;
use crate::edit::{Change, ChangeKind, EditTarget, PendingEdits, Resolve, edit_text};
use crate::grid::{ColumnFilter, FilterOp, ResultData};
use crate::metadata::{MetaStatus, Metadata};
use crate::{CancelCellEdit, CopySelection, EditCell, PasteRows, SubmitEdits};
use gpui_kit::component::tooltip::Tooltip;

/// Grids kept per run; later result sets are summarized in the log only.
const MAX_RESULT_SETS: usize = 30;

// ----- grid delegate ----------------------------------------------------------

/// What a grid action applies to.
#[derive(Clone, Copy)]
enum Target {
    /// The selected cell, row or column.
    Selection,
    /// One row (from the context menu).
    Row(usize),
    /// Every visible row.
    All,
}

pub struct ResultDelegate {
    pub(crate) data: ResultData,
    widths: Vec<Pixels>,
    pub(crate) panel: WeakEntity<ResultsPanel>,
    pub(crate) set_ix: usize,
    /// Changes staged on this result, shown until submitted or reverted.
    pending: PendingEdits,
    /// Cell being edited (row, column).
    editing: Option<(RowRef, usize)>,
    /// The cell editor has received focus (a blur before that is not the
    /// user leaving the cell).
    edit_focused: bool,
    cell_input: Entity<InputState>,
    editable: bool,
    filter_editor: Entity<ColumnFilterEditor>,
    /// Column whose filter popup is open.
    pub(crate) filter_open: Option<usize>,
    /// Key / foreign key / NOT NULL marks of each column (editable results).
    marks: Vec<ColumnMark>,
}

/// What the header says about a column of the edited table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ColumnMark {
    pub key: bool,
    /// `schema.table` the column references.
    pub references: Option<String>,
    pub required: bool,
}

/// Marks of the result columns named `columns` (table column names) of
/// `table`, with the foreign keys going out of it.
pub(crate) fn column_marks(
    columns: &[String],
    table: Option<&rowlens_sql::TableMeta>,
    foreign_keys: &[rowlens_core::ForeignKeyInfo],
) -> Vec<ColumnMark> {
    columns
        .iter()
        .map(|name| {
            let meta = table.and_then(|t| t.columns.iter().find(|c| &c.name == name));
            ColumnMark {
                key: meta.is_some_and(|c| c.primary_key),
                references: foreign_keys
                    .iter()
                    .find(|fk| &fk.source_column == name)
                    .map(|fk| format!("{}.{}", fk.target_schema, fk.target_table)),
                required: meta.is_some_and(|c| !c.nullable && !c.primary_key),
            }
        })
        .collect()
}

/// A visible grid row: a fetched row (by data index) or a new one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowRef {
    Data(usize),
    New(usize),
}

impl ResultDelegate {
    fn row_ref(&self, view_row: usize) -> RowRef {
        let fetched = self.data.visible_len();
        if view_row < fetched {
            RowRef::Data(self.data.data_index(view_row))
        } else {
            RowRef::New(view_row - fetched)
        }
    }

    /// Text of a cell as currently staged (the editor's starting text).
    fn current_text(&self, view_row: usize, col: usize) -> String {
        match self.row_ref(view_row) {
            RowRef::Data(ix) => match self.pending.cell(ix, col) {
                Some(v) => v.clone().unwrap_or_default(),
                None => edit_text(&self.data.data_row(ix)[col]),
            },
            RowRef::New(i) => self
                .pending
                .inserts
                .get(i)
                .and_then(|r| r[col].clone())
                .flatten()
                .unwrap_or_default(),
        }
    }
}

impl TableDelegate for ResultDelegate {
    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let text = if self.data.is_filtered() {
            "No rows match the filter. Clear it to see every row."
        } else {
            "The query returned no rows."
        };
        v_flex()
            .size_full()
            .justify_center()
            .items_center()
            .gap_2()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::Inbox).size_8())
            .child(text)
    }

    fn columns_count(&self, _: &App) -> usize {
        self.data.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.data.visible_len() + self.pending.inserts.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> TableColumn {
        let col = &self.data.columns[col_ix];
        let column = TableColumn::new(format!("c{col_ix}"), col.name.clone())
            .width(self.widths.get(col_ix).copied().unwrap_or(px(120.)))
            // Cells pad themselves, so their highlight fills the whole cell.
            .p_0();
        // A server-mode page is a new table: show the sort it was fetched with.
        match self.data.sort() {
            Some((c, false)) if c == col_ix => column.ascending(),
            Some((c, true)) if c == col_ix => column.descending(),
            _ => column.sortable(),
        }
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.data.set_sort(match sort {
            ColumnSort::Ascending => Some((col_ix, false)),
            ColumnSort::Descending => Some((col_ix, true)),
            ColumnSort::Default => None,
        });
        // Server-side paging re-queries with the new ORDER BY.
        let (panel, set_ix) = (self.panel.clone(), self.set_ix);
        cx.defer(move |cx| {
            panel
                .update(cx, |p, cx| p.grid_view_changed(set_ix, cx))
                .ok();
        });
        cx.notify();
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let col = &self.data.columns[col_ix];
        let active = self.data.column_filter(col_ix).is_some();
        let theme = cx.theme();
        let funnel_color = if active {
            theme.link
        } else {
            theme.muted_foreground
        };
        let table = cx.entity().downgrade();
        let editor = self.filter_editor.clone();
        let content_editor = editor.clone();
        let mark = self.marks.get(col_ix).cloned().unwrap_or_default();
        let name_tip = match &mark.references {
            Some(target) => format!("{} → {target}", col.name),
            None => col.name.clone(),
        };
        // Name on top (bold, full colour), type below (small, faint); the
        // filter button only shows on hover or while a filter is active.
        h_flex()
            .id(("th", col_ix))
            .group("th")
            .size_full()
            .px_2()
            .gap_1()
            .overflow_hidden()
            .tooltip(move |window, cx| Tooltip::new(name_tip.clone()).build(window, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .justify_center()
                    .child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .text_sm()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .when(mark.key, |this| {
                                this.child(
                                    Icon::new(IconName::KeyRound)
                                        .xsmall()
                                        .text_color(theme.warning),
                                )
                            })
                            .when(mark.references.is_some(), |this| {
                                this.child(
                                    Icon::new(IconName::ArrowUpRight)
                                        .xsmall()
                                        .text_color(theme.info),
                                )
                            })
                            .child(div().min_w_0().truncate().child(col.name.clone()))
                            .when(mark.required, |this| {
                                this.child(div().text_color(theme.danger).child("*"))
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground.opacity(0.8))
                            .truncate()
                            .child(match &mark.references {
                                Some(target) => format!("{} → {target}", col.type_name),
                                None => col.type_name.clone(),
                            }),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .when(!active, |this| {
                        this.invisible().group_hover("th", |s| s.visible())
                    })
                    .child(
                        Popover::new(("column-filter", col_ix))
                            .open(self.filter_open == Some(col_ix))
                            .on_open_change(move |open, window, cx| {
                                table
                                    .update(cx, |t, cx| {
                                        t.delegate_mut().filter_open = open.then_some(col_ix);
                                        cx.notify();
                                    })
                                    .ok();
                                if *open {
                                    editor.update(cx, |e, cx| e.open(col_ix, window, cx));
                                }
                            })
                            .trigger(
                                Button::new(("filter-button", col_ix))
                                    .cursor_pointer()
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::Funnel).text_color(funnel_color))
                                    .tooltip(if active {
                                        "Column filter (active)"
                                    } else {
                                        "Filter this column"
                                    }),
                            )
                            .content(move |_, _, _| content_editor.clone()),
                    ),
            )
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if self.editing == Some((self.row_ref(row_ix), col_ix)) {
            // The box of a small input is 1.5 lines of the UI font: with a
            // large font it is taller than a compact row.
            let row = grid_row_height(cx);
            let small = f32::from(cx.theme().font_size) * 1.5 < f32::from(row);
            let compact = crate::settings::settings(cx).appearance.grid_density
                == rowlens_config::GridDensity::Compact;
            return h_flex()
                .size_full()
                .px_1()
                .items_center()
                .child(
                    div().w_full().child(
                        Input::new(&self.cell_input)
                            .id("cell-input")
                            .with_size(if compact && !small {
                                ComponentSize::XSmall
                            } else {
                                ComponentSize::Small
                            })
                            .appearance(false),
                    ),
                )
                .into_any_element();
        }
        let theme = cx.theme();
        // (text, is a placeholder like NULL, right-aligned)
        let mut tone = None;
        let (mut text, placeholder, numeric, edited, row_state) = match self.row_ref(row_ix) {
            RowRef::Data(ix) => {
                let deleted = self.pending.deletes.contains(&ix);
                let state = if deleted { Some(theme.danger) } else { None };
                match self.pending.cell(ix, col_ix) {
                    Some(None) => ("NULL".to_string(), true, false, true, state),
                    Some(Some(t)) => (t.clone(), false, false, true, state),
                    None => {
                        let v = &self.data.data_row(ix)[col_ix];
                        tone = match v {
                            Value::Bool(true) => Some(crate::contrast::text(theme.success, cx)),
                            Value::Bool(false) => Some(crate::contrast::text(theme.danger, cx)),
                            Value::Json(_) => Some(crate::contrast::text(theme.info, cx)),
                            _ => None,
                        };
                        let shown = match v {
                            // One line of JSON, whatever the stored layout; avoid parsing huge blobs on every frame.
                            Value::Json(j) if j.len() <= 512 => {
                                rowlens_core::structured::compact_json(j)
                                    .unwrap_or_else(|| crate::tools::one_line(j, 512))
                            }
                            Value::Json(j) => crate::tools::one_line(j, 512),
                            Value::Text(s) => match s.find('\n') {
                                Some(pos) => {
                                    format!("{} …", crate::tools::truncate_chars(&s[..pos], 512))
                                }
                                None if s.len() > 512 => crate::tools::truncate_chars(s, 512),
                                None => s.clone(),
                            },
                            // A whole REAL / DOUBLE keeps its `.0`, so it does
                            // not read as an integer next to 1.5 in the column.
                            Value::Float(f)
                                if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 =>
                            {
                                format!("{f:.1}")
                            }
                            v => v.display().into_owned(),
                        };
                        (
                            shown,
                            matches!(v, Value::Null | Value::Unsupported(_)),
                            v.is_numeric(),
                            false,
                            state,
                        )
                    }
                }
            }
            RowRef::New(i) => {
                let state = Some(theme.success);
                match self.pending.inserts.get(i).and_then(|r| r[col_ix].clone()) {
                    None => ("<default>".to_string(), true, false, false, state),
                    Some(None) => ("NULL".to_string(), true, false, true, state),
                    Some(Some(t)) => (t, false, false, true, state),
                }
            }
        };
        // Keep cells on one line; the value viewer shows all of it.
        if let Some(pos) = text.find('\n') {
            text.truncate(pos);
            text.push_str(" …");
        }
        let deleted = row_state == Some(theme.danger);
        h_flex()
            .size_full()
            .px_2()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .when_some(row_state, |this, color| this.bg(color.opacity(0.12)))
            .when(edited, |this| this.bg(theme.warning.opacity(0.28)))
            .when(numeric, |this| this.justify_end())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(deleted, |this| this.line_through())
                    .when_some(tone.filter(|_| !placeholder), |this, color| {
                        this.text_color(color)
                    })
                    .when(placeholder, |this| {
                        this.italic().text_color(theme.muted_foreground)
                    })
                    .child(text),
            )
            .into_any_element()
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let mut menu = menu.scrollable(true);
        if self.editable {
            menu = edit_menu(menu, self.panel.clone(), self.set_ix, row_ix).separator();
        }
        grid_menu(menu, self.panel.clone(), self.set_ix, Some(row_ix), None)
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        Some(self.current_text(row_ix, col_ix).into())
    }
}

/// Row height of the result grids, as chosen in the settings.
fn grid_row_height(cx: &App) -> Pixels {
    let appearance = &crate::settings::settings(cx).appearance;
    px(appearance.grid_density.row_height(appearance.ui_font_size))
}

/// The cells of a selected block: its columns and the fetched rows in it
/// (rows past the fetched ones, i.e. staged inserts, are left out).
fn range_block(
    data: &ResultData,
    rows: std::ops::Range<usize>,
    cols: std::ops::Range<usize>,
) -> (Vec<rowlens_core::Column>, Vec<rowlens_core::Row>) {
    let columns = data.columns[cols.clone()].to_vec();
    let block = rows
        .filter(|r| *r < data.visible_len())
        .map(|r| data.visible_row(r)[cols.clone()].to_vec())
        .collect();
    (columns, block)
}

/// One "copy" menu entry: the selection (or `target`) as `format`, or as
/// plain text when `format` is `None`.
fn copy_item(
    panel: &WeakEntity<ResultsPanel>,
    set_ix: usize,
    label: String,
    target: Target,
    format: Option<Format>,
) -> PopupMenuItem {
    let panel = panel.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        panel
            .update(cx, |p, cx| match format {
                Some(f) => p.copy_as(set_ix, target, f, window, cx),
                None => p.copy_selection(set_ix, window, cx),
            })
            .ok();
    })
}

/// Copy entries shared by the context menu and the toolbar. With a menu
/// context the formats go in two submenus ("as CSV, JSON…"), which keeps
/// the menu short; without one they are listed flat.
fn grid_menu(
    menu: PopupMenu,
    panel: WeakEntity<ResultsPanel>,
    set_ix: usize,
    row: Option<usize>,
    sub: Option<(&mut Window, &mut Context<PopupMenu>)>,
) -> PopupMenu {
    let one = row.map_or(Target::Selection, Target::Row);
    let one_label = if row.is_some() {
        "Copy row(s) as"
    } else {
        "Copy selection as"
    };
    let mut menu =
        menu.item(copy_item(&panel, set_ix, "Copy".into(), one, None).icon(IconName::Copy));
    match sub {
        Some((window, cx)) => {
            for (label, target) in [(one_label, one), ("Copy all rows as", Target::All)] {
                let panel = panel.clone();
                menu = menu.submenu(label, window, cx, move |mut sub, _, _| {
                    for f in Format::ALL {
                        sub = sub.item(copy_item(&panel, set_ix, f.to_string(), target, Some(f)));
                    }
                    sub
                });
            }
        }
        None => {
            for (label, target) in [(one_label, one), ("Copy all rows as", Target::All)] {
                menu = menu.separator();
                for f in Format::ALL {
                    menu = menu.item(copy_item(
                        &panel,
                        set_ix,
                        format!("{label} {f}"),
                        target,
                        Some(f),
                    ));
                }
            }
        }
    }
    menu
}

/// "Filter by this value" entries for the cell at (`row`, `col`).
fn filter_menu(
    menu: PopupMenu,
    panel: WeakEntity<ResultsPanel>,
    set_ix: usize,
    row: usize,
    col: usize,
) -> PopupMenu {
    let item = |label: &str, exclude: bool| {
        let panel = panel.clone();
        PopupMenuItem::new(label.to_owned()).on_click(move |_, _, cx| {
            panel
                .update(cx, |p, cx| p.filter_by_cell(set_ix, row, col, exclude, cx))
                .ok();
        })
    };
    menu.item(item("Filter by this value", false).icon(IconName::Funnel))
        .item(item("Exclude this value", true))
}

/// Editing entries of the row context menu.
fn edit_menu(
    menu: PopupMenu,
    panel: WeakEntity<ResultsPanel>,
    set_ix: usize,
    row: usize,
) -> PopupMenu {
    let item =
        |label: &str,
         f: fn(&mut ResultsPanel, usize, usize, &mut Window, &mut Context<ResultsPanel>)| {
            let panel = panel.clone();
            PopupMenuItem::new(label.to_owned()).on_click(move |_, window, cx| {
                panel.update(cx, |p, cx| f(p, set_ix, row, window, cx)).ok();
            })
        };
    menu.item(item("Edit cell", |p, s, _, w, cx| {
        p.edit_selected(s, w, cx)
    }))
    .item(item("Set NULL", |p, s, _, w, cx| p.set_null(s, w, cx)))
    .item(item("Add row", |p, s, _, w, cx| p.add_row(s, w, cx)))
    .item(item("Paste rows from clipboard", |p, s, _, w, cx| {
        p.paste_rows(s, w, cx)
    }))
    .item(item("Duplicate row(s)", |p, s, r, _, cx| {
        let rows = p.target_rows(s, Some(r), cx);
        p.duplicate_rows(s, rows, cx)
    }))
    .item(item("Delete / restore row(s)", |p, s, r, _, cx| {
        let rows = p.target_rows(s, Some(r), cx);
        p.toggle_delete_rows(s, rows, cx)
    }))
    .item(item("Revert row(s)", |p, s, r, _, cx| {
        let rows = p.target_rows(s, Some(r), cx);
        p.revert_rows(s, rows, cx)
    }))
}

// ----- log --------------------------------------------------------------------

enum LogStatus {
    Running,
    Rows { count: u64, elapsed: Duration },
    Affected { count: u64, elapsed: Duration },
    Failed(String),
    Cancelled,
    Info,
}

struct LogEntry {
    /// One-line preview of the statement, or an informational message.
    text: SharedString,
    status: LogStatus,
}

/// Whether a result set can be edited.
enum Editability {
    /// The statement is still streaming rows.
    Loading,
    /// Waiting for a schema's metadata.
    Resolving(String),
    ReadOnly(SharedString),
    Editable(EditTarget),
}

/// Column widths (by name) and the horizontal scroll of a grid.
struct CarriedView {
    names: Vec<String>,
    widths: Vec<Pixels>,
    scroll_x: Pixels,
}

impl CarriedView {
    fn of(table: &TableState<ResultDelegate>) -> Self {
        let d = table.delegate();
        let names: Vec<String> = d.data.columns.iter().map(|c| c.name.clone()).collect();
        let widths = (0..names.len())
            .map(|i| {
                table
                    .col_width(i)
                    .or_else(|| d.widths.get(i).copied())
                    .unwrap_or(px(120.))
            })
            .collect();
        Self {
            names,
            widths,
            scroll_x: table.horizontal_scroll_handle.offset().x,
        }
    }

    /// Whether `columns` are the ones this view was taken from.
    fn fits(&self, columns: &[Column]) -> bool {
        columns.len() == self.names.len()
            && columns.iter().zip(&self.names).all(|(c, n)| &c.name == n)
    }
}

struct ResultSet {
    title: SharedString,
    table: Entity<TableState<ResultDelegate>>,
    filter: Entity<InputState>,
    page_size_select: Entity<SelectState<SearchableVec<Choice<usize>>>>,
    /// Table the rows came from, as the default INSERT target.
    source_table: Option<String>,
    summary: Option<SharedString>,
    /// The statement that produced the rows.
    sql: String,
    /// The statement returned rows (paging on the server makes sense).
    is_query: bool,
    /// Rows are fetched one page at a time, filtered and sorted by the server.
    server: Option<ServerPaging>,
    /// The rows are an EXPLAIN plan of this driver.
    plan_kind: Option<DriverKind>,
    /// Parsed execution plan, for EXPLAIN results.
    plan: Option<PlanNode>,
    /// Show the plan tree rather than the raw rows.
    show_plan: bool,
    edit: Editability,
    _subscriptions: Vec<Subscription>,
}

/// Server-side paging state of a result set. It survives the re-query: the
/// panel hands it to the set created for the page.
#[derive(Clone, PartialEq)]
struct ServerPaging {
    /// The query as the user wrote it, before wrapping.
    base_sql: String,
    page: usize,
    page_size: usize,
    /// Rows matching the filters, once the count query returns.
    total_rows: Option<u64>,
    sort: Option<(usize, bool)>,
    filters: BTreeMap<usize, ColumnFilter>,
    /// Primary-key columns of the result, when known: without a user sort,
    /// pages are then fetched by key ("seek") instead of `OFFSET`.
    key_columns: Option<Vec<String>>,
    /// `cursors[p]`: last key of page `p`, where page `p + 1` starts.
    cursors: Vec<Vec<String>>,
}

impl ServerPaging {
    /// Key to start the current page after, if keyset paging applies
    /// (`Some(None)` for the first page).
    fn keyset_after(&self) -> Option<Option<&[String]>> {
        self.key_columns.as_ref()?;
        if self.sort.is_some() {
            return None;
        }
        match self.page {
            0 => Some(None),
            p => self.cursors.get(p - 1).map(|c| Some(c.as_slice())),
        }
    }

    fn pages(&self) -> Option<usize> {
        self.total_rows
            .map(|t| (t as usize).div_ceil(self.page_size).max(1))
    }
}

/// Whether server-paged results count their rows without being asked.
fn auto_count(cx: &App) -> bool {
    crate::settings::settings(cx).query.auto_count_rows
}

pub enum ResultsEvent {
    /// Save staged changes of a result set (the console runs them).
    Submit {
        set_ix: usize,
        table: String,
        target: crate::edit::EditTarget,
        changes: Vec<Change>,
    },
    /// Reload a result set from the server with rewritten SQL (pagination/filter/sort).
    /// Open `sql` in a new console named `title` (foreign-key navigation).
    OpenQuery { title: String, sql: String },
    /// Export every row of `sql` to a file (re-run, streamed).
    ExportAll { sql: String, table: Option<String> },
    ReloadServer {
        sql: String,
        /// Counts the rows matching the filters (server mode only).
        count_sql: Option<String>,
    },
}

impl EventEmitter<ResultsEvent> for ResultsPanel {}

// ----- panel ------------------------------------------------------------------

pub struct ResultsPanel {
    log: Vec<LogEntry>,
    /// Bumped on every `clear`, so the lines of a new run animate in again.
    log_run: u64,
    sets: Vec<ResultSet>,
    /// 0 = Output, n = sets[n - 1].
    active: usize,
    /// Set receiving the rows of the running statement, if any.
    current_set: Option<usize>,
    /// Rows received for the running statement (also when not displayed).
    current_rows: u64,
    current_sql: String,
    statement_count: usize,
    /// Statements of the last script that did not run after an error.
    skipped: usize,
    dialect: Dialect,
    show_value: bool,
    viewer: Entity<EditorState>,
    viewer_title: SharedString,
    /// The cell shown in the value panel, when one cell is selected.
    viewer_cell: Option<ViewerCell>,
    /// Folded paths of the JSON tree.
    viewer_folded: std::collections::HashSet<String>,
    /// Show structured values as text instead of a tree.
    viewer_text_mode: bool,
    viewer_error: Option<SharedString>,
    metadata: Entity<Metadata>,
    /// Schema for unqualified table names (MySQL console on another database).
    default_schema: Option<String>,
    /// The connection rejects writes.
    read_only: bool,
    /// A save is running (no edits meanwhile).
    saving: bool,
    preview: Entity<EditorState>,
    /// Paging state for the next result set (a server-mode re-query).
    next_server: Option<ServerPaging>,
    /// How the grid looked before a server re-query (sort, filter, page):
    /// the new grid keeps the column widths and the sideways scroll.
    carried_view: Option<CarriedView>,
    /// The COUNT query of a server-mode re-query, and whether it is running.
    count_sql: Option<String>,
    counting: bool,
    /// The next result set holds an EXPLAIN plan of this driver.
    expect_plan: Option<DriverKind>,
    /// Where the last right button press in a grid happened.
    right_press: Option<Point<Pixels>>,
    /// The open cell context menu, where it is shown.
    cell_menu: Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>,
    _metadata_subscription: Subscription,
}

/// What the value panel knows about its cell.
#[derive(Debug, Clone)]
struct ViewerCell {
    set_ix: usize,
    row: usize,
    col: usize,
    kind: ViewerKind,
    /// Parsed document (JSON, or an array as a JSON array) for the tree.
    tree: Option<serde_json::Value>,
    editable: bool,
    /// Column type, for the quick-value buttons.
    type_name: String,
}

/// One-click values offered for a column type: (label, value to stage).
/// `None` stages SQL NULL.
fn quick_values(type_name: &str, dialect: Dialect) -> Vec<(&'static str, Option<String>)> {
    let ty = type_name.to_ascii_lowercase();
    let mut out: Vec<(&'static str, Option<String>)> = Vec::new();
    if ty.starts_with("bool") || ty == "tinyint(1)" {
        let (t, f) = if dialect == Dialect::MySql {
            ("1", "0")
        } else {
            ("true", "false")
        };
        out.push(("true", Some(t.into())));
        out.push(("false", Some(f.into())));
    }
    let now = chrono::Local::now();
    if ty.starts_with("timestamp") || ty.starts_with("datetime") {
        out.push(("Now", Some(now.format("%Y-%m-%d %H:%M:%S").to_string())));
    } else if ty == "date" {
        out.push(("Today", Some(now.format("%Y-%m-%d").to_string())));
    } else if ty.starts_with("time") {
        out.push(("Now", Some(now.format("%H:%M:%S").to_string())));
    }
    if ty == "uuid" {
        out.push(("New UUID", Some(uuid::Uuid::new_v4().to_string())));
    }
    out.push(("NULL", None));
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewerKind {
    Plain,
    Json,
    Array,
}

/// Kind of a column for the value panel, from its type and a sample value.
fn viewer_kind(type_name: &str, value: &Value) -> ViewerKind {
    let ty = type_name.to_ascii_lowercase();
    if matches!(value, Value::Json(_)) || ty.contains("json") {
        ViewerKind::Json
    } else if ty.starts_with('_') || ty.ends_with("[]") {
        ViewerKind::Array
    } else {
        ViewerKind::Plain
    }
}

/// The value to stage for a structured cell's text, or why it is invalid.
/// An array accepts PostgreSQL's `{a,b}` syntax or a JSON array.
fn structured_input(kind: ViewerKind, text: &str) -> Result<String, String> {
    use rowlens_core::structured::{parse_pg_array, pg_array_literal};
    let trimmed = text.trim();
    match kind {
        ViewerKind::Plain => Ok(text.to_owned()),
        _ if trimmed.is_empty() => Ok(String::new()),
        ViewerKind::Json => serde_json::from_str::<serde_json::Value>(trimmed)
            .map(|_| trimmed.to_owned())
            .map_err(|e| format!("Not valid JSON: {e}")),
        ViewerKind::Array if trimmed.starts_with('[') => {
            serde_json::from_str::<serde_json::Value>(trimmed)
                .ok()
                .and_then(|j| pg_array_literal(&j))
                .ok_or_else(|| "Not a valid JSON array.".to_owned())
        }
        ViewerKind::Array => parse_pg_array(trimmed)
            .map(|_| trimmed.to_owned())
            .ok_or_else(|| {
                "Write the array as {a,b,c} or as a JSON array [\"a\",\"b\"].".to_owned()
            }),
    }
}

impl ResultsPanel {
    pub fn new(metadata: Entity<Metadata>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let viewer = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .soft_wrap(true)
        });
        let preview = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .line_number(false)
                .soft_wrap(true)
        });
        let metadata_subscription = Self::observe_metadata(&metadata, cx);
        Self {
            log: Vec::new(),
            log_run: 0,
            sets: Vec::new(),
            active: 0,
            current_set: None,
            current_rows: 0,
            current_sql: String::new(),
            statement_count: 0,
            skipped: 0,
            dialect: Dialect::Generic,
            show_value: false,
            viewer,
            viewer_title: "Select a cell".into(),
            viewer_cell: None,
            viewer_folded: Default::default(),
            viewer_text_mode: false,
            viewer_error: None,
            metadata,
            default_schema: None,
            read_only: false,
            saving: false,
            preview,
            next_server: None,
            carried_view: None,
            count_sql: None,
            counting: false,
            expect_plan: None,
            right_press: None,
            cell_menu: None,
            _metadata_subscription: metadata_subscription,
        }
    }

    /// Results waiting for a schema become editable once it loads.
    fn observe_metadata(metadata: &Entity<Metadata>, cx: &mut Context<Self>) -> Subscription {
        cx.observe(metadata, |this, _, cx| {
            for ix in 0..this.sets.len() {
                if matches!(this.sets[ix].edit, Editability::Resolving(_)) {
                    this.resolve_edit(ix, cx);
                }
            }
        })
    }

    /// The console switched database.
    pub fn set_metadata(
        &mut self,
        metadata: Entity<Metadata>,
        default_schema: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self._metadata_subscription = Self::observe_metadata(&metadata, cx);
        self.metadata = metadata;
        self.default_schema = default_schema;
    }

    pub fn set_source_info(&mut self, dialect: Dialect, read_only: bool) {
        self.dialect = dialect;
        self.read_only = read_only;
    }

    /// Whether anything has run since the last clear.
    pub fn has_results(&self) -> bool {
        !self.sets.is_empty() || !self.log.is_empty()
    }

    /// Staged changes across every result set.
    pub fn pending_count(&self, cx: &App) -> usize {
        self.sets
            .iter()
            .map(|s| s.table.read(cx).delegate().pending.count())
            .sum()
    }

    /// Forget previous results before a new run.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.log.clear();
        self.log_run += 1;
        self.sets.clear();
        self.active = 0;
        self.current_set = None;
        self.statement_count = 0;
        self.skipped = 0;
        cx.notify();
    }

    pub fn info(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.log.push(LogEntry {
            text: text.into(),
            status: LogStatus::Info,
        });
        cx.notify();
    }

    /// A statement starts running.
    pub fn begin(&mut self, sql: &str, cx: &mut Context<Self>) {
        self.counting = self.count_sql.as_deref() == Some(sql);
        self.statement_count += 1;
        self.current_set = None;
        self.current_rows = 0;
        self.current_sql = sql.to_owned();
        self.log.push(LogEntry {
            text: preview(sql).into(),
            status: LogStatus::Running,
        });
        cx.notify();
    }

    pub fn apply(&mut self, event: QueryEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            QueryEvent::Columns(_) if self.counting => {}
            QueryEvent::Rows(rows) if self.counting => {
                let total = rows
                    .first()
                    .and_then(|r| r.first())
                    .and_then(|v| v.display().trim().parse::<u64>().ok());
                if let Some(state) = self.sets.iter_mut().rev().find_map(|s| s.server.as_mut()) {
                    state.total_rows = total;
                }
            }
            QueryEvent::Done { elapsed, .. } if self.counting => {
                self.counting = false;
                self.count_sql = None;
                if let Some(entry) = self.log.last_mut() {
                    entry.status = LogStatus::Rows { count: 1, elapsed };
                }
            }
            QueryEvent::Columns(columns) if !columns.is_empty() => {
                if self.sets.len() < MAX_RESULT_SETS {
                    self.add_set(columns, window, cx);
                }
            }
            QueryEvent::Columns(_) => {}
            QueryEvent::Rows(rows) => {
                self.current_rows += rows.len() as u64;
                // Only the first result set after a re-query takes it.
                let carried = self.carried_view.take();
                if let Some(ix) = self.current_set {
                    self.sets[ix].table.update(cx, |t, cx| {
                        let d = t.delegate_mut();
                        let first_batch = d.data.len() == 0;
                        d.data.push(rows);
                        if first_batch {
                            d.widths = (0..d.data.columns.len())
                                .map(|i| px(d.data.estimate_width(i)))
                                .collect();
                            // The same columns as before a re-query: keep
                            // their widths and where the user had scrolled.
                            let carried = carried.filter(|c| c.fits(&d.data.columns));
                            if let Some(c) = &carried {
                                d.widths = c.widths.clone();
                            }
                            t.refresh(cx);
                            if let Some(c) = carried {
                                let mut offset = t.horizontal_scroll_handle.offset();
                                offset.x = c.scroll_x;
                                t.horizontal_scroll_handle.set_offset(offset);
                            }
                        }
                        cx.notify();
                    });
                }
            }
            QueryEvent::Done {
                rows_affected,
                elapsed,
            } => {
                // No rows came (an empty filter result): nothing to carry on.
                self.carried_view = None;
                let status = if let Some(ix) = self.current_set {
                    let count = self.current_rows;
                    self.sets[ix].summary = Some(
                        format!(
                            "{} in {}",
                            plural(count as usize, "row"),
                            format_ms(elapsed.as_millis() as u64)
                        )
                        .into(),
                    );
                    // Apply any sort/filter the user set while rows were arriving.
                    self.sets[ix].table.update(cx, |t, cx| {
                        t.delegate_mut().data.refresh();
                        cx.notify();
                    });
                    self.sets[ix].sql = self.current_sql.clone();
                    self.parse_plan(ix, cx);
                    self.resolve_edit(ix, cx);
                    LogStatus::Rows { count, elapsed }
                } else if self.current_rows > 0 {
                    LogStatus::Rows {
                        count: self.current_rows,
                        elapsed,
                    }
                } else {
                    LogStatus::Affected {
                        count: rows_affected.unwrap_or(0),
                        elapsed,
                    }
                };
                if let Some(entry) = self.log.last_mut() {
                    entry.status = status;
                }
            }
        }
        cx.notify();
    }

    fn add_set(&mut self, columns: Vec<Column>, window: &mut Window, cx: &mut Context<Self>) {
        let set_ix = self.sets.len();
        let panel = cx.entity().downgrade();
        let cell_input = cx.new(|cx| InputState::new(window, cx));
        let filter_editor = cx.new(|cx| ColumnFilterEditor::new(window, cx));
        let editor_for_table = filter_editor.clone();
        let table = cx.new(|cx| {
            let delegate = ResultDelegate {
                data: ResultData::new(columns),
                widths: Vec::new(),
                marks: Vec::new(),
                panel,
                set_ix,
                pending: PendingEdits::default(),
                editing: None,
                edit_focused: false,
                cell_input: cell_input.clone(),
                editable: false,
                filter_editor: editor_for_table,
                filter_open: None,
            };
            TableState::new(delegate, window, cx)
                .cell_selectable(true)
                .row_selectable(true)
        });
        filter_editor.update(cx, |e, _| e.set_table(table.downgrade()));
        let server = self.next_server.take();
        let plan_kind = self.expect_plan.take();
        if let Some(state) = &server {
            // Show the filters and sort the server applied.
            table.update(cx, |t, _| {
                let data = &mut t.delegate_mut().data;
                for (col, filter) in &state.filters {
                    data.set_column_filter(*col, Some(filter.clone()));
                }
                data.set_sort(state.sort);
            });
        }
        let base_sql = server
            .as_ref()
            .map_or(self.current_sql.clone(), |s| s.base_sql.clone());
        // Paging re-runs the text without its bind values: not for
        // parameterized statements.
        let is_query = plan_kind.is_none()
            && rowlens_sql::analyze(&base_sql, self.dialect).kind
                == rowlens_sql::StatementKind::Query
            && rowlens_sql::extract_params(&base_sql, self.dialect).is_empty();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter rows…"));
        let page_choices = vec![
            Choice::new(100usize, "100 / page"),
            Choice::new(500usize, "500 / page"),
            Choice::new(1000usize, "1,000 / page"),
            Choice::new(5000usize, "5,000 / page"),
            Choice::new(0usize, "All rows"),
        ];
        let initial_page_ix = match server.as_ref().map(|s| s.page_size) {
            Some(100) => 0,
            Some(500) => 1,
            Some(1000) => 2,
            Some(5000) => 3,
            Some(n) => {
                // Custom size from settings: fallback to closest or 500.
                let _ = n;
                1
            }
            None => 4,
        };
        let page_size_select = cx.new(|cx| {
            SelectState::new(
                page_choices,
                Some(IndexPath::new(initial_page_ix)),
                window,
                cx,
            )
            .searchable(true)
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &page_size_select,
                window,
                move |this, _, event: &SelectEvent<SearchableVec<Choice<usize>>>, _, cx| {
                    if let SelectEvent::Confirm(Some(size)) = event {
                        this.set_page_size(set_ix, *size, cx);
                    }
                },
            ),
            // Filter counts and chips live in the panel.
            cx.observe(&table, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &table,
                window,
                move |this, _, event: &TableEvent, window, cx| match event {
                    TableEvent::SelectCell(..)
                    | TableEvent::SelectRow(_)
                    | TableEvent::SelectColumn(_) => {
                        this.update_viewer(set_ix, window, cx);
                    }
                    // DataTable's own menu never opens on a cell: the cell's
                    // right-click handler stops the event before the table's
                    // menu trigger sees it. Show ours at the pointer instead.
                    TableEvent::RightClickedCell(row, col) => {
                        this.open_cell_menu(set_ix, *row, *col, window, cx);
                    }
                    TableEvent::DoubleClickedCell(row, col) => {
                        if matches!(this.sets[set_ix].edit, Editability::Editable(_)) {
                            this.start_edit(set_ix, *row, *col, window, cx);
                        } else {
                            this.show_value = true;
                            this.update_viewer(set_ix, window, cx);
                        }
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &cell_input,
                window,
                move |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.commit_edit(set_ix, true, window, cx),
                    InputEvent::Focus => {
                        this.sets[set_ix].table.update(cx, |t, _| {
                            t.delegate_mut().edit_focused = true;
                        });
                    }
                    InputEvent::Blur => {
                        let focused = this.sets[set_ix].table.read(cx).delegate().edit_focused;
                        if focused {
                            this.commit_edit(set_ix, false, window, cx);
                        }
                    }
                    _ => {}
                },
            ),
            crate::live_input::on_text_change(&filter, window, cx, move |this, input, _, cx| {
                let text = input.read(cx).value().to_string();
                this.sets[set_ix].table.update(cx, |t, cx| {
                    t.delegate_mut().data.set_filter(&text);
                    cx.notify();
                });
                cx.notify();
            }),
        ];
        self.sets.push(ResultSet {
            title: format!("Result {}", set_ix + 1).into(),
            table,
            filter,
            page_size_select,
            source_table: rowlens_sql::source_table(&base_sql, self.dialect),
            summary: None,
            sql: self.current_sql.clone(),
            is_query,
            server,
            plan_kind,
            plan: None,
            show_plan: plan_kind.is_some(),
            edit: if plan_kind.is_some() {
                Editability::ReadOnly("execution plan".into())
            } else {
                Editability::Loading
            },
            _subscriptions: subscriptions,
        });
        self.current_set = Some(set_ix);
        self.active = set_ix + 1;
    }

    /// The running statement failed (or was cancelled).
    pub fn fail(&mut self, error: &Error, location: Option<String>, cx: &mut Context<Self>) {
        let status = match error {
            Error::Cancelled => LogStatus::Cancelled,
            e => LogStatus::Failed(with_location(&e.to_string(), location.as_deref())),
        };
        match self.log.last_mut() {
            Some(entry) if matches!(entry.status, LogStatus::Running) => entry.status = status,
            _ => self.log.push(LogEntry {
                text: SharedString::default(),
                status,
            }),
        }
        self.active = 0;
        cx.notify();
    }

    /// A statement is still marked as running when the run stops early.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        self.expect_plan = None;
        self.next_server = None;
        self.count_sql = None;
        self.counting = false;
        for entry in &mut self.log {
            if matches!(entry.status, LogStatus::Running) {
                entry.status = LogStatus::Cancelled;
            }
        }
        // A result that never got its Done (cancelled, force-stopped) must
        // not keep saying "Running…".
        for set in &mut self.sets {
            if set.summary.is_none() {
                let rows = set.table.read(cx).delegate().data.len();
                set.summary = Some(format!("Stopped · {}", plural(rows, "row")).into());
            }
        }
        cx.notify();
    }

    // ----- copy / export ------------------------------------------------------

    fn export_options(&self, set_ix: usize, cx: &App) -> Options {
        let set = &self.sets[set_ix];
        // Key columns (as named in the result) of an editable result.
        let key_columns = match &set.edit {
            Editability::Editable(target) => {
                let data = &set.table.read(cx).delegate().data;
                target
                    .key
                    .iter()
                    .filter_map(|&k| data.columns.get(k).map(|c| c.name.clone()))
                    .collect()
            }
            _ => Vec::new(),
        };
        Options {
            table: set
                .source_table
                .clone()
                .unwrap_or_else(|| "my_table".into()),
            dialect: self.dialect,
            key_columns,
            ..Options::default()
        }
    }

    /// Export formats offered for a result: UPDATE / upsert only when the
    /// rows have a known primary key.
    fn export_formats(&self, set_ix: usize) -> Vec<Format> {
        let mut formats = Format::FILES.to_vec();
        if matches!(self.sets[set_ix].edit, Editability::Editable(_)) {
            formats.extend(Format::KEYED);
        }
        formats
    }

    /// Ctrl+C: the selected cell's value, row (TSV) or column (one per line).
    fn copy_selection(&mut self, set_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.sets[set_ix].table.read(cx);
        let data = &table.delegate().data;
        let fetched = data.visible_len();
        let text = match table.selected_range() {
            // Several cells (drag, shift-click, Ctrl+A): a block as TSV.
            Some((rows, cols)) => {
                let (columns, block) = range_block(data, rows, cols);
                if block.is_empty() {
                    return;
                }
                let opts = Options {
                    header: false,
                    ..Options::default()
                };
                rowlens_export::to_string(Format::Tsv, &columns, &block, &opts)
                    .trim_end_matches('\n')
                    .to_owned()
            }
            None => match table.selection() {
                TableSelection::Cell(r, _) | TableSelection::Row(r) if r >= fetched => return,
                TableSelection::Cell(r, c) => raw_text(&data.visible_row(r)[c]),
                TableSelection::Row(r) => {
                    let opts = Options {
                        header: false,
                        ..Options::default()
                    };
                    rowlens_export::to_string(
                        Format::Tsv,
                        &data.columns,
                        [data.visible_row(r)],
                        &opts,
                    )
                    .trim_end()
                    .to_owned()
                }
                TableSelection::Column(c) => (0..data.visible_len())
                    .map(|r| raw_text(&data.visible_row(r)[c]))
                    .collect::<Vec<_>>()
                    .join("\n"),
                TableSelection::None => return,
            },
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification(Notification::info("Copied to clipboard"), cx);
    }

    fn copy_as(
        &mut self,
        set_ix: usize,
        target: Target,
        format: Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = self.export_options(set_ix, cx);
        let table = self.sets[set_ix].table.read(cx);
        let data = &table.delegate().data;
        // A menu opened inside the selected block acts on the whole block.
        let target = match (target, table.selected_range()) {
            (Target::Row(r), Some((rows, _))) if rows.contains(&r) => Target::Selection,
            (t, _) => t,
        };
        if matches!(target, Target::Selection)
            && let Some((rows, cols)) = table.selected_range()
        {
            let (columns, block) = range_block(data, rows, cols);
            let text = rowlens_export::to_string(format, &columns, &block, &options);
            let count = block.len();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            window.push_notification(
                Notification::info(format!("Copied {} as {format}", plural(count, "row"))),
                cx,
            );
            return;
        }
        let row = match target {
            Target::Row(r) => Some(r),
            Target::Selection => match table.selection() {
                TableSelection::Row(r) | TableSelection::Cell(r, _) => Some(r),
                _ => None,
            },
            Target::All => None,
        };
        let (text, count) = match row {
            Some(r) if r < data.visible_len() => (
                rowlens_export::to_string(format, &data.columns, [data.visible_row(r)], &options),
                1,
            ),
            _ => {
                let snapshot = data.snapshot();
                (
                    rowlens_export::to_string(format, &snapshot.columns, snapshot.rows(), &options),
                    snapshot.len(),
                )
            }
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification(
            Notification::info(format!("Copied {} as {format}", plural(count, "row"))),
            cx,
        );
    }

    /// Export every row of a result set: the statement is re-run and
    /// streamed to a file by the Export tool (not through the grid).
    fn export_all(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        let set = &self.sets[set_ix];
        let sql = set
            .server
            .as_ref()
            .map_or_else(|| set.sql.clone(), |s| s.base_sql.clone());
        cx.emit(ResultsEvent::ExportAll {
            sql,
            table: set.source_table.clone(),
        });
    }

    /// Ask for a file and write the visible rows of a result set to it.
    fn export(
        &mut self,
        set_ix: usize,
        format: Format,
        selected_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = self.export_options(set_ix, cx);
        let (columns, rows) = {
            let data = &self.sets[set_ix].table.read(cx).delegate().data;
            if selected_only {
                let rows = self.target_rows(set_ix, None, cx);
                let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
                    window.push_notification(Notification::warning("Select some rows first."), cx);
                    return;
                };
                range_block(data, *first..*last + 1, 0..data.columns.len())
            } else {
                let snapshot = data.snapshot();
                (snapshot.columns.clone(), snapshot.rows().cloned().collect())
            }
        };
        let base = self.sets[set_ix]
            .source_table
            .as_deref()
            .map(|t| t.rsplit('.').next().unwrap_or(t).to_owned())
            .unwrap_or_else(|| "result".into());
        let suggested = format!("{base}.{}", format.extension());
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let picked = cx.prompt_for_new_path(&dir, Some(&suggested));

        cx.spawn_in(window, async move |_, cx| {
            let path = match picked.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                Ok(Err(e)) => {
                    return notify(
                        cx,
                        Notification::error(format!("Cannot open the file dialog: {e}")),
                    );
                }
                Err(_) => return,
            };
            let target = path.clone();
            let written = cx
                .background_spawn(async move {
                    let file = std::fs::File::create(&target)?;
                    let mut out = std::io::BufWriter::new(file);
                    let n = rowlens_export::write(&mut out, format, &columns, &rows, &options)?;
                    out.flush()?;
                    Ok::<_, std::io::Error>(n)
                })
                .await;
            let note = match written {
                Ok(n) => Notification::success(format!("Exported {n} rows to {}", path.display())),
                Err(e) => Notification::error(format!("Export to {} failed: {e}", path.display())),
            };
            notify(cx, note);
        })
        .detach();
    }

    /// Print the loaded rows as a report (PDF with an embedded Unicode font,
    /// or printable HTML).
    fn export_report(
        &mut self,
        set_ix: usize,
        pdf: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let set = &self.sets[set_ix];
        let snapshot = set.table.read(cx).delegate().data.snapshot();
        let base = set
            .source_table
            .as_deref()
            .map(|t| t.rsplit('.').next().unwrap_or(t).to_owned())
            .unwrap_or_else(|| "report".into());
        let wide = snapshot.columns.len() > 6;
        let report = rowlens_report::Report {
            title: set
                .source_table
                .clone()
                .unwrap_or_else(|| set.title.to_string()),
            page_size: rowlens_report::PageSize::A4,
            orientation: if wide {
                rowlens_report::Orientation::Landscape
            } else {
                rowlens_report::Orientation::Portrait
            },
            sql: set.sql.clone(),
            show_row_numbers: true,
        };
        let ext = if pdf { "pdf" } else { "html" };
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let picked = cx.prompt_for_new_path(&dir, Some(&format!("{base}.{ext}")));
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let target = path.clone();
            let written = cx
                .background_spawn(async move {
                    let rows: Vec<Row> = snapshot.rows().cloned().collect();
                    let data = rowlens_report::ReportData {
                        columns: &snapshot.columns,
                        rows: &rows,
                    };
                    let bytes = if pdf {
                        rowlens_report::render_pdf(&report, &data).map_err(std::io::Error::other)?
                    } else {
                        rowlens_report::render_html(&report, &data).into_bytes()
                    };
                    std::fs::write(&target, bytes)?;
                    Ok::<_, std::io::Error>(rows.len())
                })
                .await;
            let note = match written {
                Ok(n) => {
                    Notification::success(format!("Report of {n} rows saved to {}", path.display()))
                }
                Err(e) => Notification::error(format!("Report to {} failed: {e}", path.display())),
            };
            notify(cx, note);
        })
        .detach();
    }

    /// Foreign-key navigation from a cell: the referenced row (when the cell
    /// is in a FK column) and the rows of other tables referencing this row.
    /// Returns `(menu label, console title, SQL)`.
    fn reference_queries(
        &self,
        set_ix: usize,
        row: usize,
        col: usize,
        cx: &App,
    ) -> Vec<(String, String, String)> {
        let set = &self.sets[set_ix];
        let Editability::Editable(target) = &set.edit else {
            return Vec::new();
        };
        let data = &set.table.read(cx).delegate().data;
        if row >= data.visible_len() {
            return Vec::new();
        }
        let values = data.visible_row(row);
        let meta = self.metadata.read(cx);
        let catalog = meta.catalog();
        let Some(schema) = target
            .schema
            .clone()
            .or_else(|| self.default_schema.clone())
            .or_else(|| catalog.default_schema.clone())
        else {
            return Vec::new();
        };
        let dialect = self.dialect;
        let q = |s: &str| rowlens_export::quote_ident(s, dialect);
        let value_of = |column: &str| {
            target
                .columns
                .iter()
                .position(|c| c == column)
                .map(|i| &values[i])
        };
        let condition = |pairs: &[(String, &Value)]| {
            pairs
                .iter()
                .map(|(c, v)| match v {
                    Value::Null => format!("{} IS NULL", q(c)),
                    v => format!("{} = {}", q(c), rowlens_export::sql_literal(v, dialect)),
                })
                .collect::<Vec<_>>()
                .join(" AND ")
        };
        let (outgoing, incoming) = meta.table_foreign_keys(&schema, &target.table);
        let this_column = target.columns.get(col).cloned().unwrap_or_default();
        let mut out = Vec::new();
        for fk in outgoing {
            if !fk.iter().any(|p| p.source_column == this_column) {
                continue;
            }
            let pairs: Option<Vec<(String, &Value)>> = fk
                .iter()
                .map(|p| value_of(&p.source_column).map(|v| (p.target_column.clone(), v)))
                .collect();
            let Some(pairs) = pairs else { continue };
            if pairs.iter().any(|(_, v)| v.is_null()) {
                continue; // no referenced row
            }
            let f = &fk[0];
            out.push((
                format!("Open referenced row in {}", f.target_table),
                f.target_table.clone(),
                format!(
                    "SELECT * FROM {}.{} WHERE {}",
                    q(&f.target_schema),
                    q(&f.target_table),
                    condition(&pairs)
                ),
            ));
        }
        for fk in incoming {
            let pairs: Option<Vec<(String, &Value)>> = fk
                .iter()
                .map(|p| value_of(&p.target_column).map(|v| (p.source_column.clone(), v)))
                .collect();
            let Some(pairs) = pairs else { continue };
            let f = &fk[0];
            let source_schema = meta.foreign_key_schema(f).unwrap_or(&schema).to_owned();
            out.push((
                format!("Rows in {} referencing this", f.source_table),
                f.source_table.clone(),
                format!(
                    "SELECT * FROM {}.{} WHERE {}",
                    q(&source_schema),
                    q(&f.source_table),
                    condition(&pairs)
                ),
            ));
        }
        out
    }

    /// The context menu of a right-clicked cell: filter, edit, copy.
    fn open_cell_menu(
        &mut self,
        set_ix: usize,
        row: usize,
        col: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(position) = self.right_press.take() else {
            tracing::debug!("cell menu: no right press recorded");
            return;
        };
        tracing::debug!("cell menu at {position:?} for cell ({row}, {col})");
        // Menu entries act on the selection: select the cell under the pointer.
        self.sets[set_ix]
            .table
            .update(cx, |t, cx| t.set_selected_cell(row, col, cx));
        let panel = cx.entity().downgrade();
        let editable = self.can_edit(set_ix);
        let navigation = self.reference_queries(set_ix, row, col, cx);
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            // A row that references (or is referenced by) many tables gets one
            // navigation entry per relation: past half the window the menu
            // scrolls instead of running off screen.
            let menu = menu.scrollable(true);
            let mut menu = filter_menu(menu, panel.clone(), set_ix, row, col).separator();
            if !navigation.is_empty() {
                for (label, title, sql) in navigation.clone() {
                    let panel = panel.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let (title, sql) = (title.clone(), sql.clone());
                        panel
                            .update(cx, |_, cx| cx.emit(ResultsEvent::OpenQuery { title, sql }))
                            .ok();
                    }));
                }
                menu = menu.separator();
            }
            if editable {
                menu = edit_menu(menu, panel.clone(), set_ix, row).separator();
            }
            grid_menu(menu, panel.clone(), set_ix, Some(row), Some((window, cx)))
        });
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, _, cx| {
            this.cell_menu = None;
            cx.notify();
        });
        self.cell_menu = Some((menu, position, subscription));
        cx.notify();
    }

    // ----- column filters -----------------------------------------------------

    /// Filter (or exclude) a cell's value in its column.
    fn filter_by_cell(
        &mut self,
        set_ix: usize,
        row: usize,
        col: usize,
        exclude: bool,
        cx: &mut Context<Self>,
    ) {
        let table = self.sets[set_ix].table.clone();
        let filter = {
            let data = &table.read(cx).delegate().data;
            if row >= data.visible_len() {
                return;
            }
            match &data.visible_row(row)[col] {
                Value::Null => ColumnFilter::Condition {
                    op: if exclude {
                        FilterOp::IsNotNull
                    } else {
                        FilterOp::IsNull
                    },
                    value: String::new(),
                },
                v => ColumnFilter::Condition {
                    op: if exclude {
                        FilterOp::NotEquals
                    } else {
                        FilterOp::Equals
                    },
                    value: v.display().into_owned(),
                },
            }
        };
        self.set_column_filter(set_ix, col, Some(filter), cx);
    }

    fn set_column_filter(
        &mut self,
        set_ix: usize,
        col: usize,
        filter: Option<ColumnFilter>,
        cx: &mut Context<Self>,
    ) {
        self.sets[set_ix].table.update(cx, |t, cx| {
            t.delegate_mut().data.set_column_filter(col, filter);
            t.refresh(cx);
            cx.notify();
        });
        self.grid_view_changed(set_ix, cx);
        cx.notify();
    }

    fn clear_column_filters(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        self.sets[set_ix].table.update(cx, |t, cx| {
            t.delegate_mut().data.clear_column_filters();
            t.refresh(cx);
            cx.notify();
        });
        self.grid_view_changed(set_ix, cx);
        cx.notify();
    }

    fn render_filter_chips(&self, set_ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let data = &self.sets[set_ix].table.read(cx).delegate().data;
        let filters: Vec<(usize, String, String)> = data
            .column_filters()
            .iter()
            .map(|(c, f)| (*c, data.columns[*c].name.clone(), f.describe()))
            .collect();
        if filters.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let chips = filters.into_iter().map(|(col, name, text)| {
            h_flex()
                .id(("filter-chip", col))
                .gap_1()
                .pl_2()
                .pr_0p5()
                .rounded_md()
                .border_1()
                .border_color(theme.primary.opacity(0.5))
                .bg(theme.primary.opacity(0.08))
                .text_xs()
                .child(
                    Icon::new(IconName::Funnel)
                        .xsmall()
                        .text_color(theme.primary),
                )
                .child(div().font_semibold().child(name))
                .child(div().truncate().max_w(px(260.)).child(text))
                .child(
                    Button::new(("remove-filter", col))
                        .cursor_pointer()
                        .xsmall()
                        .ghost()
                        .icon(IconName::Close)
                        .tooltip("Remove this filter")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_column_filter(set_ix, col, None, cx);
                        })),
                )
        });
        Some(
            h_flex()
                .flex_wrap()
                .gap_1()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(theme.border)
                .children(chips)
                .child(
                    Button::new("clear-filters")
                        .cursor_pointer()
                        .small()
                        .ghost()
                        .icon(crate::icons::CLEAR_FILTERS)
                        .label("Clear all")
                        .on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.clear_column_filters(set_ix, cx)
                            }),
                        ),
                )
                .into_any_element(),
        )
    }

    // ----- editing ------------------------------------------------------------

    /// Decide whether a finished result set can be edited.
    fn resolve_edit(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        let set = &self.sets[set_ix];
        if set.plan_kind.is_some() {
            return;
        }
        // A server-mode page is the user's query wrapped in a sub-select:
        // edit against the query itself.
        let sql = set
            .server
            .as_ref()
            .map_or(set.sql.as_str(), |s| s.base_sql.as_str());
        let columns: Vec<String> = set
            .table
            .read(cx)
            .delegate()
            .data
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect();
        let meta = self.metadata.read(cx);
        let edit = if self.read_only {
            Editability::ReadOnly("the connection is read-only".into())
        } else if meta.status == MetaStatus::Loading {
            Editability::Resolving(String::new())
        } else {
            match crate::edit::resolve_target(
                sql,
                self.dialect,
                &columns,
                &meta.catalog(),
                self.default_schema.as_deref(),
            ) {
                Ok(mut target) => {
                    target.optimistic = crate::settings::settings(cx)
                        .query
                        .detect_concurrent_changes;
                    Editability::Editable(target)
                }
                Err(Resolve::ReadOnly(reason)) => Editability::ReadOnly(reason.into()),
                Err(Resolve::NeedSchema(schema)) => match meta.error(&schema) {
                    Some(e) => {
                        Editability::ReadOnly(format!("cannot load schema {schema}: {e}").into())
                    }
                    None => Editability::Resolving(schema),
                },
            }
        };
        if let Editability::Resolving(schema) = &edit
            && !schema.is_empty()
        {
            let schema = schema.clone();
            self.metadata
                .update(cx, |m, cx| m.ensure_schema(&schema, cx));
        }
        let editable = matches!(edit, Editability::Editable(_));
        let marks = match &edit {
            Editability::Editable(target) => {
                let meta = self.metadata.read(cx);
                let catalog = meta.catalog();
                let schema = target
                    .schema
                    .clone()
                    .or_else(|| self.default_schema.clone())
                    .or_else(|| catalog.default_schema.clone())
                    .unwrap_or_default();
                let table = catalog
                    .schema(&schema)
                    .and_then(|s| s.tables.as_ref())
                    .and_then(|t| t.iter().find(|t| t.name == target.table));
                let outgoing: Vec<_> = meta
                    .table_foreign_keys(&schema, &target.table)
                    .0
                    .into_iter()
                    .flatten()
                    .collect();
                column_marks(&target.columns, table, &outgoing)
            }
            _ => Vec::new(),
        };
        self.sets[set_ix].edit = edit;
        self.sets[set_ix].table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.editable = editable;
            d.marks = marks;
            cx.notify();
        });
        cx.notify();
    }

    fn can_edit(&self, set_ix: usize) -> bool {
        !self.saving && matches!(self.sets[set_ix].edit, Editability::Editable(_))
    }

    fn start_edit(
        &mut self,
        set_ix: usize,
        row: usize,
        col: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit(set_ix) {
            return;
        }
        let table = self.sets[set_ix].table.clone();
        let (row_ref, text, input) = {
            let d = table.read(cx).delegate();
            if row >= d.data.visible_len() + d.pending.inserts.len() {
                return;
            }
            let row_ref = d.row_ref(row);
            if matches!(row_ref, RowRef::Data(ix) if d.pending.deletes.contains(&ix)) {
                return;
            }
            (row_ref, d.current_text(row, col), d.cell_input.clone())
        };
        // JSON and arrays are edited in the value panel, with room and checks.
        let structured = {
            let d = table.read(cx).delegate();
            let sample = match row_ref {
                RowRef::Data(ix) => d.data.data_row(ix)[col].clone(),
                RowRef::New(_) => Value::Null,
            };
            viewer_kind(&d.data.columns[col].type_name, &sample) != ViewerKind::Plain
        };
        if structured {
            self.show_value = true;
            self.viewer_text_mode = true;
            self.update_viewer(set_ix, window, cx);
            let viewer = self.viewer.clone();
            window.on_next_frame(move |window, cx| {
                viewer.update(cx, |e, cx| e.focus(window, cx));
            });
            return;
        }
        table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.editing = Some((row_ref, col));
            d.edit_focused = false;
            cx.notify();
        });
        input.update(cx, |i, cx| i.set_value(text, window, cx));
        // Focus once the editor is on screen: focusing an element that is not
        // rendered yet is dropped (and reported as a blur).
        window.on_next_frame(move |window, cx| {
            input.update(cx, |i, cx| i.focus(window, cx));
        });
    }

    /// Stage the edited cell's text. `refocus` returns focus to the grid.
    fn commit_edit(
        &mut self,
        set_ix: usize,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(set) = self.sets.get(set_ix) else {
            return;
        };
        let table = set.table.clone();
        let Some((row, col)) = table.read(cx).delegate().editing else {
            return;
        };
        let text = table
            .read(cx)
            .delegate()
            .cell_input
            .read(cx)
            .value()
            .to_string();
        table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.editing = None;
            stage(d, row, col, Some(text));
            cx.notify();
        });
        if refocus {
            let handle = table.focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    fn cancel_edit(&mut self, set_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.sets[set_ix].table.clone();
        table.update(cx, |t, cx| {
            t.delegate_mut().editing = None;
            cx.notify();
        });
        let handle = table.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Finish an edit in progress (before submitting or previewing).
    fn finish_editing(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        let table = self.sets[set_ix].table.clone();
        let Some((row, col)) = table.read(cx).delegate().editing else {
            return;
        };
        let text = table
            .read(cx)
            .delegate()
            .cell_input
            .read(cx)
            .value()
            .to_string();
        table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.editing = None;
            stage(d, row, col, Some(text));
            cx.notify();
        });
    }

    fn selected_cell(&self, set_ix: usize, cx: &App) -> Option<(usize, usize)> {
        match self.sets[set_ix].table.read(cx).selection() {
            TableSelection::Cell(r, c) => Some((r, c)),
            _ => None,
        }
    }

    /// The selected cell of the first result, for the UI tests.
    #[cfg(test)]
    pub fn first_selected_cell(&self, cx: &App) -> Option<(usize, usize)> {
        self.selected_cell(0, cx)
    }

    /// The rows an action applies to: every row of the selected block when
    /// `row` (the one a menu was opened on) is part of it, else just `row`.
    /// Without `row`, the selected block or the selected row. Ascending.
    fn target_rows(&self, set_ix: usize, row: Option<usize>, cx: &App) -> Vec<usize> {
        let table = self.sets[set_ix].table.read(cx);
        if let Some((rows, _)) = table.selected_range()
            && row.is_none_or(|r| rows.contains(&r))
        {
            return rows.collect();
        }
        row.or_else(|| self.selected_row(set_ix, cx))
            .into_iter()
            .collect()
    }

    fn selected_row(&self, set_ix: usize, cx: &App) -> Option<usize> {
        match self.sets[set_ix].table.read(cx).selection() {
            TableSelection::Cell(r, _) | TableSelection::Row(r) => Some(r),
            _ => None,
        }
    }

    fn edit_selected(&mut self, set_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((r, c)) = self.selected_cell(set_ix, cx) {
            self.start_edit(set_ix, r, c, window, cx);
        }
    }

    fn set_null(&mut self, set_ix: usize, _: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit(set_ix) {
            return;
        }
        let Some((r, c)) = self.selected_cell(set_ix, cx) else {
            return;
        };
        self.sets[set_ix].table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let row = d.row_ref(r);
            if !matches!(row, RowRef::Data(ix) if d.pending.deletes.contains(&ix)) {
                stage(d, row, c, None);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn add_row(&mut self, set_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit(set_ix) {
            return;
        }
        let row = self.sets[set_ix].table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let columns = d.data.columns.len();
            let i = d.pending.add_row(columns);
            let row = d.data.visible_len() + i;
            t.refresh(cx);
            t.scroll_to_row(row, cx);
            t.set_selected_cell(row, 0, cx);
            row
        });
        self.start_edit(set_ix, row, 0, window, cx);
    }

    fn duplicate_rows(&mut self, set_ix: usize, rows: Vec<usize>, cx: &mut Context<Self>) {
        for row in rows {
            self.duplicate_row(set_ix, row, cx);
        }
    }

    fn duplicate_row(&mut self, set_ix: usize, row: usize, cx: &mut Context<Self>) {
        if !self.can_edit(set_ix) {
            return;
        }
        let pk_cols: Vec<usize> = match &self.sets[set_ix].edit {
            Editability::Editable(target) => target.key.clone(),
            _ => Vec::new(),
        };
        self.sets[set_ix].table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let columns = d.data.columns.len();
            let values: Vec<Option<Option<String>>> = match d.row_ref(row) {
                RowRef::Data(ix) => {
                    let src = d.data.row(ix);
                    (0..columns)
                        .map(|c| {
                            if pk_cols.contains(&c) {
                                None
                            } else if matches!(src[c], Value::Null) {
                                Some(None)
                            } else {
                                Some(Some(crate::edit::edit_text(&src[c])))
                            }
                        })
                        .collect()
                }
                RowRef::New(i) => match d.pending.inserts.get(i) {
                    Some(src) => (0..columns)
                        .map(|c| {
                            if pk_cols.contains(&c) {
                                None
                            } else {
                                src.get(c).cloned().flatten()
                            }
                        })
                        .collect(),
                    None => return,
                },
            };
            d.pending.inserts.push(values);
            let new_row = d.data.visible_len() + d.pending.inserts.len() - 1;
            t.refresh(cx);
            t.scroll_to_row(new_row, cx);
            t.set_selected_cell(new_row, 0, cx);
        });
        cx.notify();
    }

    /// Stage the clipboard's tab-separated rows (from a spreadsheet or
    /// another grid) as new rows; nothing is written until Submit.
    fn paste_rows(&mut self, set_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit(set_ix) {
            window.push_notification(
                Notification::warning(
                    "Rows can be pasted only into an editable result: a plain SELECT \
                     from one table with a primary key.",
                ),
                cx,
            );
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            window.push_notification(Notification::warning("The clipboard has no text."), cx);
            return;
        };
        let columns = self.sets[set_ix]
            .table
            .read(cx)
            .delegate()
            .data
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>();
        let pasted = match rowlens_transfer::parse_pasted_rows(&text, &columns) {
            Ok(p) => p,
            Err(e) => {
                window.push_notification(Notification::error(e.to_string()), cx);
                return;
            }
        };
        let count = pasted.rows.len();
        self.sets[set_ix].table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.editing = None;
            for row in pasted.rows {
                let mut cells: Vec<Option<Option<String>>> = vec![None; columns.len()];
                for (c, cell) in row.into_iter().enumerate() {
                    cells[c] = match cell {
                        rowlens_transfer::PastedCell::Default => None,
                        rowlens_transfer::PastedCell::Null => Some(None),
                        rowlens_transfer::PastedCell::Text(s) => Some(Some(s)),
                    };
                }
                d.pending.inserts.push(cells);
            }
            let last = d.data.visible_len() + d.pending.inserts.len() - 1;
            t.refresh(cx);
            t.scroll_to_row(last, cx);
            t.set_selected_cell(last, 0, cx);
        });
        let header = if pasted.skipped_header {
            " (header line skipped)"
        } else {
            ""
        };
        window.push_notification(
            Notification::info(format!(
                "{} staged{header}. Preview the SQL, then Submit to save.",
                plural(count, "row")
            )),
            cx,
        );
        cx.notify();
    }

    /// Delete the rows (or restore them when all are already staged for
    /// deletion). Staged new rows are simply dropped.
    fn toggle_delete_rows(&mut self, set_ix: usize, rows: Vec<usize>, cx: &mut Context<Self>) {
        if !self.can_edit(set_ix) || rows.is_empty() {
            return;
        }
        self.sets[set_ix].table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.editing = None;
            let staged = |d: &ResultDelegate, row| match d.row_ref(row) {
                RowRef::Data(ix) => Some(d.pending.deletes.contains(&ix)),
                RowRef::New(_) => None,
            };
            let delete = rows.iter().any(|r| staged(d, *r) == Some(false));
            let mut dropped = false;
            // Last to first: dropping a new row shifts the ones after it.
            for row in rows.into_iter().rev() {
                match d.row_ref(row) {
                    RowRef::Data(ix) => {
                        if d.pending.deletes.contains(&ix) != delete {
                            d.pending.toggle_delete(ix);
                        }
                    }
                    RowRef::New(i) if i < d.pending.inserts.len() => {
                        d.pending.inserts.remove(i);
                        dropped = true;
                    }
                    RowRef::New(_) => {}
                }
            }
            if dropped {
                t.refresh(cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn delete_selected(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        let rows = self.target_rows(set_ix, None, cx);
        self.toggle_delete_rows(set_ix, rows, cx);
    }

    fn revert_rows(&mut self, set_ix: usize, rows: Vec<usize>, cx: &mut Context<Self>) {
        self.sets[set_ix].table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.editing = None;
            let mut dropped = false;
            // Last to first: dropping a new row shifts the ones after it.
            for row in rows.into_iter().rev() {
                match d.row_ref(row) {
                    RowRef::Data(ix) => d.pending.revert_row(ix),
                    RowRef::New(i) if i < d.pending.inserts.len() => {
                        d.pending.inserts.remove(i);
                        dropped = true;
                    }
                    RowRef::New(_) => {}
                }
            }
            if dropped {
                t.refresh(cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn revert_all(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        self.sets[set_ix].table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.editing = None;
            d.pending = PendingEdits::default();
            t.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Statements that save the staged changes of a result set.
    fn changes(
        &mut self,
        set_ix: usize,
        cx: &mut Context<Self>,
    ) -> Option<(crate::edit::EditTarget, Vec<Change>)> {
        self.finish_editing(set_ix, cx);
        let Editability::Editable(target) = &self.sets[set_ix].edit else {
            return None;
        };
        let d = self.sets[set_ix].table.read(cx).delegate();
        let changes = target.changes(&d.pending, |ix| d.data.data_row(ix));
        (!changes.is_empty()).then(|| (target.clone(), changes))
    }

    fn preview(&mut self, set_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((target, changes)) = self.changes(set_ix, cx) else {
            return;
        };
        let table = target.table;
        let text = changes
            .iter()
            .map(|c| format!("{};", c.sql))
            .collect::<Vec<_>>()
            .join("\n");
        self.preview
            .update(cx, |p, cx| p.set_value(text, window, cx));
        let preview = self.preview.clone();
        let panel = cx.entity().downgrade();
        let count = changes.len();
        window.open_dialog(cx, move |dialog, _, _| {
            let panel = panel.clone();
            dialog
                .title(format!("{} to {table}", plural(count, "pending change")))
                .w(px(760.))
                .child(
                    div()
                        .h(px(300.))
                        .child(Editor::new(&preview).readonly(true).h_full()),
                )
                .footer(
                    h_flex().w_full().justify_end().child(
                        Button::new("submit-preview")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(IconName::Check)
                            .label("Submit")
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                panel.update(cx, |p, cx| p.submit(set_ix, window, cx)).ok();
                            }),
                    ),
                )
        });
    }

    fn submit(&mut self, set_ix: usize, _: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some((target, changes)) = self.changes(set_ix, cx) else {
            return;
        };
        self.saving = true;
        cx.emit(ResultsEvent::Submit {
            set_ix,
            table: target.table.clone(),
            target,
            changes,
        });
        cx.notify();
    }

    /// Metadata the console uses to find a table's primary key, and the
    /// schema unqualified names resolve to.
    pub fn catalog_info(&self, cx: &App) -> (std::sync::Arc<rowlens_sql::Catalog>, Option<String>) {
        (
            self.metadata.read(cx).catalog(),
            self.default_schema.clone(),
        )
    }

    /// The console saved the changes: show the rows as stored.
    pub fn edits_saved(
        &mut self,
        set_ix: usize,
        saved: Vec<(ChangeKind, Option<Row>)>,
        cx: &mut Context<Self>,
    ) {
        self.saving = false;
        let Some(set) = self.sets.get(set_ix) else {
            return;
        };
        set.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let pending = std::mem::take(&mut d.pending);
            d.editing = None;
            let mut inserted = Vec::new();
            for (kind, row) in saved {
                match kind {
                    ChangeKind::Update { row: ix } => {
                        let new = row.unwrap_or_else(|| {
                            let mut merged = d.data.data_row(ix).clone();
                            if let Some(cells) = pending.updates.get(&ix) {
                                for (&c, v) in cells {
                                    merged[c] = typed_value(v);
                                }
                            }
                            merged
                        });
                        d.data.replace_row(ix, new);
                    }
                    ChangeKind::Insert { index } => {
                        let new = row.unwrap_or_else(|| {
                            pending.inserts[index]
                                .iter()
                                .map(|v| v.as_ref().map_or(Value::Null, typed_value))
                                .collect()
                        });
                        inserted.push(new);
                    }
                    ChangeKind::Delete { .. } => {}
                }
            }
            d.data.push(inserted);
            d.data.remove_rows(&pending.deletes);
            d.data.refresh();
            t.refresh(cx);
            cx.notify();
        });
        // The footer described the fetch; say what the grid holds now.
        let rows = self.sets[set_ix].table.read(cx).delegate().data.len();
        self.sets[set_ix].summary = Some(format!("{} · changes saved", plural(rows, "row")).into());
        cx.notify();
    }

    /// Saving failed; the staged changes stay for another try.
    /// A script stopped at an error: `count` statements after it never ran.
    pub fn skipped_after_error(&mut self, count: usize, cx: &mut Context<Self>) {
        self.skipped = count;
        self.info(
            format!(
                "Stopped at the error: {} after it {} not run.",
                plural(count, "statement"),
                if count == 1 { "was" } else { "were" }
            ),
            cx,
        );
    }

    pub fn save_failed(&mut self, cx: &mut Context<Self>) {
        self.saving = false;
        cx.notify();
    }

    // ----- value viewer -------------------------------------------------------

    fn update_viewer(&mut self, set_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_value {
            cx.notify();
            return;
        }
        let can_edit = self.can_edit(set_ix);
        let table = self.sets[set_ix].table.read(cx);
        let d = table.delegate();
        let data = &d.data;
        let rows = data.visible_len() + d.pending.inserts.len();
        let mut cell = None;
        let (title, text): (String, String) = match table.selection() {
            TableSelection::Cell(r, c) if r < rows => {
                let col = &data.columns[c];
                let (sample, deleted) = match d.row_ref(r) {
                    RowRef::Data(ix) => (
                        data.data_row(ix)[c].clone(),
                        d.pending.deletes.contains(&ix),
                    ),
                    RowRef::New(_) => (Value::Null, false),
                };
                let kind = viewer_kind(&col.type_name, &sample);
                let raw = match d.row_ref(r) {
                    RowRef::Data(ix) if d.pending.cell(ix, c).is_none() => match &sample {
                        Value::Json(_) | Value::Bytes(_) => viewer_text(&sample),
                        v => edit_text(v),
                    },
                    _ => d.current_text(r, c),
                };
                let tree = match kind {
                    ViewerKind::Json => serde_json::from_str(&raw).ok(),
                    ViewerKind::Array => rowlens_core::structured::parse_pg_array(&raw),
                    ViewerKind::Plain => None,
                };
                let text = match (kind, &tree) {
                    (ViewerKind::Json, Some(j)) => serde_json::to_string_pretty(j).unwrap_or(raw),
                    _ => raw,
                };
                cell = Some(ViewerCell {
                    set_ix,
                    row: r,
                    col: c,
                    kind,
                    tree,
                    editable: can_edit && !deleted && !matches!(sample, Value::Bytes(_)),
                    type_name: col.type_name.clone(),
                });
                (format!("{} · {}", col.name, col.type_name), text)
            }
            TableSelection::Row(r) if r >= data.visible_len() => ("New row".into(), String::new()),
            TableSelection::Row(r) => (
                format!("Row {}", r + 1),
                data.columns
                    .iter()
                    .zip(data.visible_row(r))
                    .map(|(c, v)| format!("{}: {}", c.name, viewer_text(v)))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => ("Select a cell".into(), String::new()),
        };
        let same_cell = matches!(
            (&self.viewer_cell, &cell),
            (Some(a), Some(b)) if (a.set_ix, a.row, a.col) == (b.set_ix, b.row, b.col)
        );
        if !same_cell {
            self.viewer_folded.clear();
        }
        let json = cell.as_ref().is_some_and(|c| c.kind == ViewerKind::Json);
        self.viewer_error = None;
        self.viewer_cell = cell;
        self.viewer_title = title.into();
        self.viewer.update(cx, |e, cx| {
            let language = if json { "json" } else { "text" };
            if e.language_name() != language {
                e.set_highlighter(language, cx);
            }
            e.set_value(text, window, cx);
        });
        cx.notify();
    }

    /// Stage the value panel's text into its cell.
    fn apply_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = self.viewer_cell.clone().filter(|c| c.editable) else {
            return;
        };
        if !self.can_edit(cell.set_ix) {
            return;
        }
        let text = self.viewer.read(cx).value().to_string();
        let value = match structured_input(cell.kind, &text) {
            Ok(v) => v,
            Err(message) => {
                self.viewer_error = Some(message.into());
                cx.notify();
                return;
            }
        };
        let table = self.sets[cell.set_ix].table.clone();
        table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let row = d.row_ref(cell.row);
            stage(d, row, cell.col, Some(value));
            cx.notify();
        });
        self.update_viewer(cell.set_ix, window, cx);
    }

    /// Stage a quick value (or NULL) into the value panel's cell.
    fn apply_quick(&mut self, value: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = self.viewer_cell.clone().filter(|c| c.editable) else {
            return;
        };
        if !self.can_edit(cell.set_ix) {
            return;
        }
        let table = self.sets[cell.set_ix].table.clone();
        table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let row = d.row_ref(cell.row);
            stage(d, row, cell.col, value);
            cx.notify();
        });
        self.update_viewer(cell.set_ix, window, cx);
    }

    /// Re-layout the JSON in the value panel (pretty or one line).
    fn reformat_viewer(&mut self, pretty: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.viewer.read(cx).value().to_string();
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(j) => {
                let out = if pretty {
                    serde_json::to_string_pretty(&j).unwrap_or(text)
                } else {
                    j.to_string()
                };
                self.viewer_error = None;
                self.viewer.update(cx, |e, cx| e.set_value(out, window, cx));
            }
            Err(e) => self.viewer_error = Some(format!("Not valid JSON: {e}").into()),
        }
        cx.notify();
    }

    fn render_viewer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let cell = self.viewer_cell.as_ref();
        let structured = cell.is_some_and(|c| c.kind != ViewerKind::Plain);
        let tree = cell
            .and_then(|c| c.tree.as_ref())
            .filter(|_| !self.viewer_text_mode);
        let editable = cell.is_some_and(|c| c.editable);
        let is_json = cell.is_some_and(|c| c.kind == ViewerKind::Json);
        v_flex()
            .w(px(360.))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(self.viewer_title.clone()),
                    )
                    .when(structured, |this| {
                        this.child(
                            Button::new("viewer-tree")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label("Tree")
                                .selected(!self.viewer_text_mode)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.viewer_text_mode = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("viewer-text")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .label("Text")
                                .selected(self.viewer_text_mode)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.viewer_text_mode = true;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .map(|this| match tree {
                Some(doc) => this.child(self.render_tree(doc, cx)),
                None => this.child(
                    div().flex_1().min_h_0().child(
                        Editor::new(&self.viewer)
                            .bordered(false)
                            .readonly(!editable)
                            .h_full(),
                    ),
                ),
            })
            .when_some(self.viewer_error.clone(), |this, message| {
                this.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(message),
                )
            })
            .when(cell.is_some() && (editable || is_json), |this| {
                let in_text = tree.is_none();
                this.child(
                    h_flex()
                        .px_2()
                        .py_1()
                        .gap_1()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .when(is_json && in_text, |this| {
                            this.child(
                                Button::new("viewer-format")
                                    .cursor_pointer()
                                    .small()
                                    .ghost()
                                    .icon(crate::icons::FORMAT)
                                    .label("Format")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reformat_viewer(true, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("viewer-minify")
                                    .cursor_pointer()
                                    .small()
                                    .ghost()
                                    .icon(crate::icons::MINIFY)
                                    .label("Minify")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reformat_viewer(false, window, cx)
                                    })),
                            )
                        })
                        .when(editable && in_text, |this| {
                            let quick = cell
                                .map(|c| quick_values(&c.type_name, self.dialect))
                                .unwrap_or_default();
                            this.children(quick.into_iter().enumerate().map(
                                |(ix, (label, value))| {
                                    Button::new(("viewer-quick", ix))
                                        .cursor_pointer()
                                        .small()
                                        .ghost()
                                        .label(label)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_quick(value.clone(), window, cx)
                                        }))
                                },
                            ))
                        })
                        .child(div().flex_1())
                        .when(editable && !in_text, |this| {
                            this.child(
                                Button::new("viewer-edit")
                                    .cursor_pointer()
                                    .small()
                                    .ghost()
                                    .icon(IconName::Pencil)
                                    .label("Edit")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.viewer_text_mode = true;
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(editable && in_text, |this| {
                            this.child(
                                Button::new("viewer-revert")
                                    .cursor_pointer()
                                    .small()
                                    .ghost()
                                    .icon(crate::icons::REVERT)
                                    .label("Revert")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(c) = this.viewer_cell.clone() {
                                            this.update_viewer(c.set_ix, window, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("viewer-apply")
                                    .cursor_pointer()
                                    .small()
                                    .primary()
                                    .icon(crate::icons::APPLY)
                                    .label("Apply")
                                    .tooltip("Stage this value; Save writes it to the database")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_viewer(window, cx)
                                    })),
                            )
                        }),
                )
            })
    }

    fn render_tree(&self, doc: &serde_json::Value, cx: &mut Context<Self>) -> impl IntoElement {
        use rowlens_core::structured::{TreeKind, tree_rows};
        const MAX_ROWS: usize = 2000;
        let theme = cx.theme();
        let folded = &self.viewer_folded;
        let rows = tree_rows(doc, &|p| folded.contains(p));
        let total = rows.len();
        v_flex()
            .id("viewer-tree")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1()
            .font_family(theme.mono_font_family.clone())
            .text_sm()
            .children(
                rows.into_iter()
                    .take(MAX_ROWS)
                    .enumerate()
                    .map(|(ix, row)| {
                        let color = match row.kind {
                            TreeKind::String => theme.success,
                            TreeKind::Number => theme.info,
                            TreeKind::Bool => theme.warning,
                            TreeKind::Null => theme.muted_foreground,
                            TreeKind::Object | TreeKind::Array => theme.muted_foreground,
                        };
                        let open = row.children > 0 && !folded.contains(&row.path);
                        let path = row.path.clone();
                        h_flex()
                            .id(("tree-row", ix))
                            .pl(px(8. + 14. * row.depth as f32))
                            .pr_2()
                            .gap_1()
                            .min_w_0()
                            .hover(|s| s.bg(theme.list_hover))
                            .child(div().w(px(12.)).flex_shrink_0().when(
                                row.children > 0,
                                |this| {
                                    this.child(
                                        Icon::new(if open {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        })
                                        .xsmall()
                                        .text_color(theme.muted_foreground),
                                    )
                                },
                            ))
                            .when(!row.key.is_empty(), |this| {
                                this.child(
                                    div()
                                        .flex_shrink_0()
                                        .font_semibold()
                                        .text_color(theme.foreground)
                                        .child(format!("{}:", row.key)),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_color(color)
                                    .when(row.kind == TreeKind::Null, |this| this.italic())
                                    .whitespace_normal()
                                    .child(row.value),
                            )
                            .when(row.children > 0, |this| {
                                this.cursor_pointer().on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if !this.viewer_folded.remove(&path) {
                                            this.viewer_folded.insert(path.clone());
                                        }
                                        cx.notify();
                                    },
                                ))
                            })
                    }),
            )
            .when(total > MAX_ROWS, |this| {
                this.child(
                    div()
                        .px_2()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} more lines; fold a branch or use Text.",
                            total - MAX_ROWS
                        )),
                )
            })
    }

    // ----- rendering ----------------------------------------------------------

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |ix: usize, label: SharedString, active: bool, cx: &mut Context<Self>| {
            div()
                .id(("result-tab", ix))
                .px_3()
                .py_1()
                .text_sm()
                .cursor_pointer()
                .border_b_2()
                .when(active, |this| {
                    this.border_color(cx.theme().primary).font_semibold()
                })
                .when(!active, |this| {
                    this.border_color(cx.theme().transparent)
                        .text_color(cx.theme().muted_foreground)
                })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active = ix;
                    cx.notify();
                }))
        };
        let errors = self
            .log
            .iter()
            .any(|e| matches!(e.status, LogStatus::Failed(_)));
        let output_label: SharedString = if errors {
            "Output ●".into()
        } else {
            "Output".into()
        };

        let mut tabs = vec![tab(0, output_label, self.active == 0, cx).into_any_element()];
        for (i, set) in self.sets.iter().enumerate() {
            // One result: the line below the grid says how many rows it has.
            let label = if self.sets.len() == 1 {
                set.title.clone()
            } else {
                let rows = set.table.read(cx).delegate().data.len() as u64;
                format!("{} ({})", set.title, crate::data_tools::group_digits(rows)).into()
            };
            tabs.push(tab(i + 1, label, self.active == i + 1, cx).into_any_element());
        }
        h_flex()
            .id("result-tabs")
            .overflow_x_scroll()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(tabs)
    }

    fn render_grid_toolbar(&self, set_ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let set = &self.sets[set_ix];
        let data = &set.table.read(cx).delegate().data;
        // The line below the grid says how many rows there are. Here only what
        // it does not say: how many a filter leaves, and how far a run is.
        let count: Option<SharedString> = if data.is_filtered() {
            let visible = crate::data_tools::group_digits(data.visible_len() as u64);
            Some(format!("{visible} of {}", plural(data.len(), "row")).into())
        } else if set.server.is_none() && set.summary.is_none() {
            Some(plural(data.len(), "row").into())
        } else {
            None
        };
        let panel = cx.entity().downgrade();
        let export_panel = panel.clone();
        let export_formats = self.export_formats(set_ix);

        h_flex()
            .gap_2()
            // A narrow results pane wraps the actions instead of hiding them.
            .flex_wrap()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                // Short placeholder so it never truncates when the toolbar
                // fills up (pending edits add buttons); the syntax is in the tooltip.
                div()
                    .id(("grid-filter", set_ix))
                    .flex_1()
                    .min_w(px(150.))
                    .max_w(px(260.))
                    .tooltip(|window, cx| {
                        Tooltip::new("Filter rows: any text, or column: text").build(window, cx)
                    })
                    .child(Input::new(&set.filter).small().cleanable(true)),
            )
            .when_some(count, |el, count| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .whitespace_nowrap()
                        .child(count),
                )
            })
            .when_some(set.server.as_ref(), |el, state| {
                let page = state.page;
                let pages = state.pages();
                let last = match pages {
                    Some(pages) => page + 1 >= pages,
                    None => data.len() < state.page_size,
                };
                let label = match (pages, state.total_rows) {
                    (Some(pages), Some(total)) => {
                        format!(
                            "Page {} of {pages} · {}",
                            page + 1,
                            plural(total as usize, "row")
                        )
                    }
                    _ => format!("Page {}", page + 1),
                };
                el.child(
                    Button::new(("prev-page", set_ix))
                        .cursor_pointer()
                        .small()
                        .ghost()
                        .icon(IconName::ChevronLeft)
                        .tooltip("Previous page")
                        .disabled(page == 0)
                        .pointer_if(!(page == 0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_page(set_ix, page.saturating_sub(1), cx);
                        })),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .whitespace_nowrap()
                        .child(label),
                )
                .when(pages.is_none(), |el| {
                    let busy = self.counting || self.next_server.is_some();
                    el.child(
                        Button::new(("count-rows", set_ix))
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .label("Count rows")
                            .tooltip("Run COUNT(*) for this result. Settings can do it every time.")
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.count_rows(set_ix, cx);
                            })),
                    )
                })
                .child(
                    Button::new(("next-page", set_ix))
                        .cursor_pointer()
                        .small()
                        .ghost()
                        .icon(IconName::ChevronRight)
                        .tooltip("Next page")
                        .disabled(last)
                        .pointer_if(!last)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_page(set_ix, page + 1, cx);
                        })),
                )
            })
            .when(set.is_query, |el| {
                el.child(
                    div()
                        .w(px(crate::pick::SELECT_SHORT_WIDTH))
                        .child(crate::pick::select(&set.page_size_select)),
                )
            })
            .when(set.plan.is_some(), |el| {
                el.child(
                    Button::new(("plan-view", set_ix))
                        .cursor_pointer()
                        .small()
                        .ghost()
                        .icon(crate::icons::PLAN)
                        .label("Plan")
                        .selected(set.show_plan)
                        .tooltip("Show the plan as a tree (off: the raw rows)")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let set = &mut this.sets[set_ix];
                            set.show_plan = !set.show_plan;
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .child(self.render_edit_controls(set_ix, cx))
            .child(
                crate::pick::action_menu("copy-menu", IconName::Copy, "Copy")
                    .tooltip("Copy the selected cells, a row or all rows")
                    .dropdown_menu(move |menu, window, cx| {
                        grid_menu(menu, panel.clone(), set_ix, None, Some((window, cx)))
                    }),
            )
            .child(
                crate::pick::action_menu("export-menu", crate::icons::EXPORT, "Export")
                    .tooltip("Save the rows to a file or a report")
                    .dropdown_menu(move |mut menu, window, cx| {
                        let panel = export_panel.clone();
                        menu = menu
                            .item(
                                PopupMenuItem::new("Export all rows…")
                                    .icon(crate::icons::EXPORT)
                                    .on_click(move |_, _, cx| {
                                        panel.update(cx, |p, cx| p.export_all(set_ix, cx)).ok();
                                    }),
                            )
                            .separator();
                        let has_selection = export_panel
                            .read_with(cx, |p, cx| !p.target_rows(set_ix, None, cx).is_empty())
                            .unwrap_or(false);
                        for (label, selected_only) in [
                            ("Save selected rows as", true),
                            ("Save loaded rows as", false),
                        ] {
                            if selected_only && !has_selection {
                                continue;
                            }
                            let panel = export_panel.clone();
                            let formats = export_formats.clone();
                            menu = menu.submenu(label, window, cx, move |mut sub, _, _| {
                                for f in formats.clone() {
                                    let panel = panel.clone();
                                    sub = sub.item(
                                        PopupMenuItem::new(format!("{f} (.{})…", f.extension()))
                                            .on_click(move |_, window, cx| {
                                                panel
                                                    .update(cx, |p, cx| {
                                                        p.export(
                                                            set_ix,
                                                            f,
                                                            selected_only,
                                                            window,
                                                            cx,
                                                        )
                                                    })
                                                    .ok();
                                            }),
                                    );
                                }
                                sub
                            });
                        }
                        let panel = export_panel.clone();
                        menu.submenu("Report", window, cx, move |mut sub, _, _| {
                            for (pdf, label) in [(true, "PDF…"), (false, "HTML, printable…")] {
                                let panel = panel.clone();
                                sub = sub.item(PopupMenuItem::new(label).on_click(
                                    move |_, window, cx| {
                                        panel
                                            .update(cx, |p, cx| {
                                                p.export_report(set_ix, pdf, window, cx)
                                            })
                                            .ok();
                                    },
                                ));
                            }
                            sub
                        })
                    }),
            )
            .child(
                Button::new("value-viewer")
                    .cursor_pointer()
                    .small()
                    .ghost()
                    .icon(IconName::PanelRight)
                    .label("Value")
                    .tooltip("Value viewer: the selected cell in full")
                    .selected(self.show_value)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_value = !this.show_value;
                        this.update_viewer(set_ix, window, cx);
                    })),
            )
    }

    /// Return the effective SQL behind the active result set (including server
    /// filters, sorting and pagination, plus any client search note).
    pub fn active_effective_sql(&self, cx: &App) -> Option<String> {
        let set_ix = self
            .active
            .checked_sub(1)
            .filter(|&i| i < self.sets.len())
            .or(self.current_set)
            .or_else(|| (!self.sets.is_empty()).then_some(0))?;
        let set = self.sets.get(set_ix)?;
        let raw = set.sql.trim();
        if raw.is_empty() {
            return None;
        }
        let mut sql = clean_display_sql(raw, self.dialect);
        if !sql.ends_with(';') {
            sql.push(';');
        }
        let search = set.filter.read(cx).value().trim().to_string();
        if !search.is_empty() {
            sql.push_str(&format!("\n-- Grid search filter: {search}"));
        }
        Some(sql)
    }

    /// Open a query directly in server-paging mode. The rows are counted when
    /// the settings say so, else when the user asks (Count rows).
    ///
    /// `table` (schema, name) names the table behind `base_sql`, when there is
    /// one: its primary key (from the cached metadata) orders the pages so
    /// `LIMIT`/`OFFSET` never repeats or skips rows.
    pub fn start_server_paging(
        &mut self,
        base_sql: String,
        page_size: usize,
        table: Option<(&str, &str)>,
        cx: &mut Context<Self>,
    ) {
        // Refresh / a new WHERE re-reads the same table: keep how its grid
        // looked (ignored by a grid with other columns).
        // Tab 0 is Output; result set `i` is tab `i + 1`.
        self.carried_view = self
            .active
            .checked_sub(1)
            .and_then(|ix| self.sets.get(ix))
            .map(|set| CarriedView::of(set.table.read(cx)));
        // A query that orders its own rows keeps that order (keyset paging
        // would replace it with the key order).
        let own_order = base_sql.to_ascii_uppercase().contains("ORDER BY");
        let key_columns = table.filter(|_| !own_order).and_then(|(schema, name)| {
            let catalog = self.metadata.read(cx).catalog();
            let keys: Vec<String> = catalog
                .schema(schema)?
                .tables
                .as_ref()?
                .iter()
                .find(|t| t.name == name)?
                .columns
                .iter()
                .filter(|c| c.primary_key)
                .map(|c| c.name.clone())
                .collect();
            (!keys.is_empty()).then_some(keys)
        });
        let state = ServerPaging {
            base_sql: base_sql.clone(),
            page: 0,
            page_size: page_size.max(1),
            total_rows: None,
            sort: None,
            filters: BTreeMap::new(),
            key_columns,
            cursors: Vec::new(),
        };
        let sql = rowlens_sql::rewrite_query_stable(
            self.dialect,
            &base_sql,
            &[],
            None,
            state.key_columns.as_deref().unwrap_or_default(),
            Some(state.page_size),
            Some(0),
        );
        let count_sql =
            auto_count(cx).then(|| rowlens_sql::build_count_query(self.dialect, &base_sql, &[]));
        self.count_sql = count_sql.clone();
        self.next_server = Some(state);
        cx.emit(ResultsEvent::ReloadServer { sql, count_sql });
        cx.notify();
    }

    fn set_page_size(&mut self, set_ix: usize, size: usize, cx: &mut Context<Self>) {
        let Some(set) = self.sets.get(set_ix) else {
            return;
        };
        if self.counting || self.next_server.is_some() {
            return;
        }
        if size == 0 {
            if let Some(state) = &set.server {
                let sql = state.base_sql.clone();
                cx.emit(ResultsEvent::ReloadServer {
                    sql,
                    count_sql: None,
                });
            }
            return;
        }
        match &set.server {
            Some(existing) => {
                let mut state = existing.clone();
                state.page_size = size;
                state.page = 0;
                state.cursors.clear();
                let need_count = auto_count(cx);
                self.request_page(set_ix, state, need_count, cx);
            }
            None => {
                let data = &set.table.read(cx).delegate().data;
                let key_columns = match &set.edit {
                    Editability::Editable(target) if !target.key.is_empty() => target
                        .key
                        .iter()
                        .map(|&k| data.columns.get(k).map(|c| c.name.clone()))
                        .collect::<Option<Vec<_>>>(),
                    _ => None,
                };
                let state = ServerPaging {
                    base_sql: set.sql.clone(),
                    page: 0,
                    page_size: size,
                    total_rows: None,
                    sort: data.sort(),
                    filters: data.column_filters().clone(),
                    key_columns,
                    cursors: Vec::new(),
                };
                self.request_page(set_ix, state, auto_count(cx), cx);
            }
        }
    }

    /// Count the rows of a server-paged result now (and read its page again).
    fn count_rows(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        if let Some(state) = self.sets.get(set_ix).and_then(|s| s.server.clone()) {
            self.request_page(set_ix, state, true, cx);
        }
    }

    fn set_page(&mut self, set_ix: usize, page: usize, cx: &mut Context<Self>) {
        let Some(mut state) = self.sets.get(set_ix).and_then(|s| s.server.clone()) else {
            return;
        };
        // Moving forward by key: remember where this page ends.
        if page == state.page + 1 && state.keyset_after().is_some() {
            let data = &self.sets[set_ix].table.read(cx).delegate().data;
            let last = data.len().checked_sub(1).and_then(|ix| {
                let row = data.row(ix);
                let names = state.key_columns.as_ref()?;
                names
                    .iter()
                    .map(|n| {
                        let col = data.columns.iter().position(|c| &c.name == n)?;
                        match row.get(col)? {
                            Value::Null | Value::Bytes(_) => None,
                            v => Some(crate::edit::edit_text(v)),
                        }
                    })
                    .collect::<Option<Vec<_>>>()
            });
            state.cursors.truncate(state.page);
            match last {
                Some(key) => state.cursors.push(key),
                // A key we cannot quote: page by OFFSET from now on.
                None => state.key_columns = None,
            }
        }
        state.page = page;
        let need_count = auto_count(cx);
        self.request_page(set_ix, state, need_count, cx);
    }

    /// The sort or the column filters of a grid changed: a server-mode
    /// result fetches its first page again with them.
    pub(crate) fn grid_view_changed(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        let Some(set) = self.sets.get(set_ix) else {
            return;
        };
        let Some(old) = &set.server else { return };
        let data = &set.table.read(cx).delegate().data;
        let mut state = old.clone();
        state.sort = data.sort();
        state.filters = data.column_filters().clone();
        if state.sort == old.sort && state.filters == old.filters {
            return;
        }
        state.page = 0;
        state.total_rows = None;
        state.cursors.clear();
        self.request_page(set_ix, state, auto_count(cx), cx);
    }

    /// Ask the console to run one page of `state`, and the row count when
    /// `count` is set and it is not known yet. COUNT(*) reads every matching
    /// row, which on a big table is a heavy scan, so it is opt-in.
    fn request_page(
        &mut self,
        set_ix: usize,
        state: ServerPaging,
        count: bool,
        cx: &mut Context<Self>,
    ) {
        if self.counting || self.next_server.is_some() {
            return; // a page is already on its way
        }
        if self.pending_count(cx) > 0 {
            self.info(
                "Save or revert the staged changes before changing the page.",
                cx,
            );
            return;
        }
        let columns = &self.sets[set_ix].table.read(cx).delegate().data.columns;
        let filters = filter_specs(columns, &state.filters);
        let sort = state.sort.and_then(|(col, descending)| {
            columns.get(col).map(|c| rowlens_sql::SortSpec {
                column: c.name.clone(),
                direction: if descending {
                    rowlens_sql::SortDirection::Desc
                } else {
                    rowlens_sql::SortDirection::Asc
                },
            })
        });
        let sql = match (state.keyset_after(), &state.key_columns) {
            (Some(after), Some(keys)) => rowlens_sql::rewrite_query_keyset(
                self.dialect,
                &state.base_sql,
                &filters,
                keys,
                after,
                state.page_size,
            ),
            _ => rowlens_sql::rewrite_query_stable(
                self.dialect,
                &state.base_sql,
                &filters,
                sort.as_ref(),
                state.key_columns.as_deref().unwrap_or_default(),
                Some(state.page_size),
                Some(state.page * state.page_size),
            ),
        };
        let count_sql = (count && state.total_rows.is_none())
            .then(|| rowlens_sql::build_count_query(self.dialect, &state.base_sql, &filters));
        self.count_sql = count_sql.clone();
        self.next_server = Some(state);
        self.carried_view = Some(CarriedView::of(self.sets[set_ix].table.read(cx)));
        cx.emit(ResultsEvent::ReloadServer { sql, count_sql });
        cx.notify();
    }

    /// Mark the next result set as an EXPLAIN plan.
    pub fn expect_plan(&mut self, kind: DriverKind) {
        self.expect_plan = Some(kind);
    }

    /// Turn the rows of an EXPLAIN result into a plan tree.
    fn parse_plan(&mut self, set_ix: usize, cx: &mut Context<Self>) {
        let Some(kind) = self.sets[set_ix].plan_kind else {
            return;
        };
        let parsed = {
            let data = &self.sets[set_ix].table.read(cx).delegate().data;
            let rows: Vec<&Row> = (0..data.len()).map(|i| data.row(i)).collect();
            plan_from_rows(kind, &rows)
        };
        match parsed {
            Ok(plan) => self.sets[set_ix].plan = Some(plan),
            Err(e) => {
                self.sets[set_ix].show_plan = false;
                self.info(format!("Could not read the plan: {e}"), cx);
            }
        }
    }

    fn render_edit_controls(&self, set_ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let set = &self.sets[set_ix];
        let muted = cx.theme().muted_foreground;
        match &set.edit {
            Editability::Loading => div().into_any_element(),
            Editability::Resolving(_) => div()
                .text_xs()
                .text_color(muted)
                .child("checking whether rows are editable…")
                .into_any_element(),
            Editability::ReadOnly(reason) => div()
                .id("read-only")
                .text_xs()
                .text_color(muted)
                .child("Read-only")
                .tooltip({
                    let reason = reason.clone();
                    move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(format!(
                            "Rows cannot be edited: {reason}"
                        ))
                        .build(window, cx)
                    }
                })
                .into_any_element(),
            Editability::Editable(target) => {
                let pending = set.table.read(cx).delegate().pending.count();
                let busy = self.saving;
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .id("editable")
                            .text_xs()
                            .text_color(muted)
                            .child("Editable")
                            .mr_1()
                            .tooltip({
                                let table = target.table.clone();
                                move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(format!(
                                        "Rows are editable: changes go to {table}"
                                    ))
                                    .build(window, cx)
                                }
                            }),
                    )
                    .child(
                        Button::new("add-row")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(IconName::Plus)
                            .tooltip("Add row")
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.add_row(set_ix, window, cx)
                            })),
                    )
                    .child(
                        Button::new("delete-row")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(IconName::Trash)
                            .tooltip("Delete / restore the selected rows")
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.delete_selected(set_ix, cx)),
                            ),
                    )
                    .child(
                        Button::new("set-null")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .label("Set NULL")
                            .tooltip("Set the selected cell to NULL")
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_null(set_ix, window, cx)
                            })),
                    )
                    .when(pending > 0, |this| {
                        this.child(
                            Button::new("revert-edits")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .icon(IconName::Undo2)
                                .tooltip("Revert all staged changes")
                                .disabled(busy)
                                .pointer_if(!busy)
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.revert_all(set_ix, cx)),
                                ),
                        )
                        .child(
                            Button::new("preview-edits")
                                .cursor_pointer()
                                .small()
                                .ghost()
                                .icon(IconName::Eye)
                                .tooltip("Preview the SQL")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.preview(set_ix, window, cx)
                                })),
                        )
                        .child(
                            Button::new("submit-edits")
                                .cursor_pointer()
                                .small()
                                .primary()
                                .icon(IconName::Check)
                                .label(if busy {
                                    "Saving…".to_string()
                                } else {
                                    format!("Submit ({pending})")
                                })
                                .tooltip(concat!(
                                    "Save the changes (",
                                    crate::primary_label!("S"),
                                    ")"
                                ))
                                .disabled(busy)
                                .pointer_if(!busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.submit(set_ix, window, cx)
                                })),
                        )
                    })
                    .child(div().w_px().h_4().mx_1().bg(cx.theme().border))
                    .into_any_element()
            }
        }
    }

    fn render_grid(&self, set_ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let set = &self.sets[set_ix];
        let chips = self.render_filter_chips(set_ix, cx);
        let cell_menu = self.cell_menu.as_ref().map(|(menu, position, _)| {
            deferred(
                anchored()
                    .position(*position)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu.clone()),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
        });
        v_flex()
            .size_full()
            .children(cell_menu)
            .child(self.render_grid_toolbar(set_ix, cx))
            .children(chips)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .key_context("ResultGrid")
                            // Capture phase: the cell stops the press before it
                            // bubbles back up here.
                            .capture_any_mouse_down(cx.listener(
                                |this, event: &MouseDownEvent, _, _| {
                                    if event.button == MouseButton::Right {
                                        this.right_press = Some(event.position);
                                    }
                                },
                            ))
                            .on_action(cx.listener(move |this, _: &CopySelection, window, cx| {
                                this.copy_selection(set_ix, window, cx);
                            }))
                            .on_action(cx.listener(move |this, _: &EditCell, window, cx| {
                                this.edit_selected(set_ix, window, cx);
                            }))
                            .on_action(cx.listener(move |this, _: &CancelCellEdit, window, cx| {
                                this.cancel_edit(set_ix, window, cx);
                            }))
                            .on_action(cx.listener(move |this, _: &PasteRows, window, cx| {
                                this.paste_rows(set_ix, window, cx);
                            }))
                            .on_action(cx.listener(move |this, _: &SubmitEdits, window, cx| {
                                this.submit(set_ix, window, cx);
                            }))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .map(|this| match (&set.plan, set.show_plan) {
                                (Some(plan), true) => this.child(render_plan(plan, cx)),
                                _ if set.summary.is_none()
                                    && set.table.read(cx).delegate().data.columns.is_empty() =>
                                {
                                    this.child(render_grid_skeleton(cx))
                                }
                                _ => this.child(
                                    // A custom row height sets no text size.
                                    div()
                                        .size_full()
                                        .text_sm()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .child(
                                            DataTable::new(&set.table)
                                                // The active cell shows where the keys go; a line
                                                // around the whole grid says nothing more.
                                                .focus_ring(false)
                                                .with_size(ComponentSize::Size(grid_row_height(cx)))
                                                .stripe(true)
                                                .bordered(false)
                                                .header_row_height(px(44.)),
                                        ),
                                ),
                            }),
                    )
                    .when(self.show_value, |this| this.child(self.render_viewer(cx))),
            )
    }

    fn render_log(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .id("output-log")
            .size_full()
            .overflow_y_scroll()
            .p_2()
            .gap_1()
            .font_family(cx.theme().mono_font_family.clone())
            .text_sm()
            .when(self.log.is_empty(), |this| {
                this.child(div().text_color(theme.muted_foreground).child(concat!(
                    crate::primary_label!("Enter"),
                    " runs the statement at the cursor, ",
                    crate::primary_label!("Shift+Enter"),
                    " the whole script.",
                )))
            })
            .children(self.log.iter().enumerate().map(|(entry_ix, entry)| {
                let run = self.log_run;
                let (status, color): (String, Hsla) = match &entry.status {
                    LogStatus::Running => ("running…".into(), theme.muted_foreground),
                    LogStatus::Rows { count, elapsed } => (
                        format!(
                            "{} in {}",
                            plural(*count as usize, "row"),
                            format_ms(elapsed.as_millis() as u64)
                        ),
                        crate::contrast::text(theme.success, cx),
                    ),
                    LogStatus::Affected { count, elapsed } => (
                        format!(
                            "{} affected in {}",
                            plural(*count as usize, "row"),
                            format_ms(elapsed.as_millis() as u64)
                        ),
                        crate::contrast::text(theme.success, cx),
                    ),
                    LogStatus::Failed(msg) => {
                        (msg.clone(), crate::contrast::text(theme.danger, cx))
                    }
                    LogStatus::Cancelled => {
                        ("cancelled".into(), crate::contrast::text(theme.warning, cx))
                    }
                    LogStatus::Info => (String::new(), theme.muted_foreground),
                };
                let is_info = matches!(entry.status, LogStatus::Info);
                let is_running = matches!(entry.status, LogStatus::Running);
                // `min_w_0` + `flex_1` let a long error or statement wrap inside
                // the panel instead of being cut at its right edge.
                let line = v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .when(is_info, |this| this.text_color(theme.muted_foreground))
                            .child(log_text(entry_ix, 0, entry.text.clone())),
                    )
                    .when(!status.is_empty(), |this| {
                        this.child(
                            h_flex()
                                .min_w_0()
                                .pl_4()
                                .gap_1p5()
                                .items_start()
                                .when(is_running, |row| {
                                    row.child(Spinner::new().xsmall().color(theme.primary))
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(color)
                                        .child(log_text(entry_ix, 1, status)),
                                ),
                        )
                    });
                crate::motion::log_enter(SharedString::from(format!("log-{run}-{entry_ix}")), line)
                    .into_any_element()
            }))
            .test_support()
    }
}

/// Text of the Output log, selectable with the mouse (`Ctrl+C` copies it).
/// `part` is 0 for the statement and 1 for its outcome.
fn log_text(entry: usize, part: usize, text: impl Into<SharedString>) -> impl IntoElement {
    let order = entry * 2 + part;
    div().cursor_text().child(
        gpui_kit::base::SelectableText::new(("log-text", order), text).document_order(order as u64),
    )
}

/// Stage a value for a cell of an existing or new row.
fn stage(d: &mut ResultDelegate, row: RowRef, col: usize, value: Option<String>) {
    match row {
        RowRef::Data(ix) => {
            let original = d.data.data_row(ix)[col].clone();
            d.pending.set_cell(ix, col, value, &original);
        }
        RowRef::New(i) => {
            if let Some(cells) = d.pending.inserts.get_mut(i) {
                // Confirming an untouched empty cell keeps the database default.
                if cells[col].is_none() && value.as_deref() == Some("") {
                    return;
                }
                cells[col] = Some(value);
            }
        }
    }
}

/// A staged value as shown after saving when the database did not return
/// the row.
fn typed_value(v: &Option<String>) -> Value {
    match v {
        None => Value::Null,
        Some(text) => Value::Text(text.clone()),
    }
}

/// Milliseconds for display; sub-millisecond runs show as "< 1 ms".
/// The column filters of a grid as server-side conditions.
fn filter_specs(
    columns: &[Column],
    filters: &BTreeMap<usize, ColumnFilter>,
) -> Vec<rowlens_sql::ColumnFilterSpec> {
    use rowlens_sql::FilterOp as Sql;
    filters
        .iter()
        .filter_map(|(col, filter)| {
            let column = columns.get(*col)?.name.clone();
            let (op, value) = match filter {
                ColumnFilter::Condition { op, value } => {
                    let op = match op {
                        FilterOp::Contains => Sql::Contains,
                        FilterOp::NotContains => Sql::NotContains,
                        FilterOp::Equals => Sql::Equals,
                        FilterOp::NotEquals => Sql::NotEquals,
                        FilterOp::StartsWith => Sql::StartsWith,
                        FilterOp::EndsWith => Sql::EndsWith,
                        FilterOp::Less => Sql::Lt,
                        FilterOp::LessOrEqual => Sql::Lte,
                        FilterOp::Greater => Sql::Gt,
                        FilterOp::GreaterOrEqual => Sql::Gte,
                        FilterOp::IsNull => Sql::IsNull,
                        FilterOp::IsNotNull => Sql::IsNotNull,
                        FilterOp::JsonPath => Sql::JsonPath,
                        FilterOp::HasItem => Sql::HasItem,
                    };
                    (op, value.clone())
                }
                ColumnFilter::Values(keep) => {
                    (Sql::In(keep.iter().cloned().collect()), String::new())
                }
            };
            Some(rowlens_sql::ColumnFilterSpec { column, op, value })
        })
        .collect()
}

/// Parse the rows an EXPLAIN statement returned.
fn plan_from_rows(kind: DriverKind, rows: &[&Row]) -> Result<PlanNode, String> {
    use rowlens_drivers::explain;
    let text = |v: &Value| match v {
        Value::Json(s) | Value::Text(s) => s.clone(),
        other => other.display().to_string(),
    };
    match kind {
        DriverKind::Postgres | DriverKind::MySql => {
            let json: String = rows
                .iter()
                .filter_map(|r| r.first())
                .map(text)
                .collect::<Vec<_>>()
                .join("\n");
            if kind == DriverKind::Postgres {
                explain::parse_postgres_explain_json(&json)
            } else {
                explain::parse_mysql_explain_json(&json)
            }
        }
        DriverKind::SqlServer => Err("EXPLAIN is not available for SQL Server yet.".into()),
        DriverKind::MongoDb | DriverKind::Redis => {
            Err("Query plans are only available for SQL databases.".into())
        }
        DriverKind::Sqlite => {
            // EXPLAIN QUERY PLAN: id, parent, notused, detail.
            let int = |v: Option<&Value>| v.and_then(|v| v.display().parse::<i64>().ok());
            let nodes: Vec<(i64, i64, String)> = rows
                .iter()
                .filter_map(|r| Some((int(r.first())?, int(r.get(1))?, text(r.get(3)?))))
                .collect();
            Ok(explain::parse_sqlite_explain_rows(&nodes))
        }
    }
}

/// The plan as an indented tree with a cost bar per node.
fn render_plan(plan: &PlanNode, cx: &App) -> impl IntoElement {
    fn flatten<'a>(node: &'a PlanNode, depth: usize, out: &mut Vec<(usize, &'a PlanNode)>) {
        out.push((depth, node));
        for child in &node.children {
            flatten(child, depth + 1, out);
        }
    }
    let mut nodes = Vec::new();
    flatten(plan, 0, &mut nodes);
    let max = plan.max_cost();
    let theme = cx.theme();
    let number = |label: &str, v: Option<f64>| {
        v.map(|v| {
            div()
                .w(px(96.))
                .text_right()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("{label} {}", trim_number(v)))
        })
    };
    v_flex()
        .id("plan-tree")
        .size_full()
        .overflow_y_scroll()
        .p_2()
        .gap_0p5()
        .children(nodes.into_iter().enumerate().map(|(i, (depth, node))| {
            let ratio = match (node.cost, max > 0.0) {
                (Some(c), true) => (c / max).clamp(0.0, 1.0),
                _ => 0.0,
            };
            let hot = ratio >= 0.5 && depth > 0;
            h_flex()
                .id(("plan-node", i))
                .gap_2()
                .px_1()
                .py_0p5()
                .rounded_sm()
                .hover(|this| this.bg(theme.accent))
                .child(div().w(px(depth as f32 * 18.)).flex_shrink_0())
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .when(hot, |this| this.text_color(theme.danger))
                        .child(node.op.clone()),
                )
                .children(node.relation.clone().map(|r| div().text_sm().child(r)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .children(node.detail.clone()),
                )
                .children(number("cost", node.cost))
                .children(number("rows", node.rows))
                .children(number("ms", node.time_ms))
                .child(
                    div()
                        .w(px(80.))
                        .h(px(6.))
                        .rounded_sm()
                        .bg(theme.muted)
                        .child(
                            div()
                                .h_full()
                                .rounded_sm()
                                .w(px((80.0 * ratio) as f32))
                                .bg(if hot { theme.danger } else { theme.primary }),
                        ),
                )
        }))
}

fn trim_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v:.2}")
    }
}

pub fn format_ms(ms: u64) -> String {
    if ms == 0 {
        "< 1 ms".into()
    } else {
        format!("{ms} ms")
    }
}

fn notify(cx: &mut AsyncWindowContext, note: Notification) {
    cx.update(|window, cx| window.push_notification(note, cx))
        .ok();
}

/// A value as copied to the clipboard: no "NULL" placeholder, bytes as hex.
fn raw_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bytes(b) if b.is_empty() => String::new(),
        Value::Bytes(b) => rowlens_core::format_hex(b),
        v => v.display().into_owned(),
    }
}

/// A value as shown in the viewer: pretty JSON, hex dump for bytes.
fn viewer_text(v: &Value) -> String {
    match v {
        Value::Json(j) => serde_json::from_str::<serde_json::Value>(j)
            .and_then(|parsed| serde_json::to_string_pretty(&parsed))
            .unwrap_or_else(|_| j.clone()),
        Value::Bytes(b) => hex_dump(b),
        v => v.display().into_owned(),
    }
}

/// Classic 16-bytes-per-line hex dump with an ASCII column.
fn hex_dump(bytes: &[u8]) -> String {
    const MAX: usize = 64 * 1024;
    let mut out = String::new();
    for (i, chunk) in bytes[..bytes.len().min(MAX)].chunks(16).enumerate() {
        let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
        let ascii: String = chunk
            .iter()
            .map(|&b| {
                if b.is_ascii_graphic() || b == b' ' {
                    b as char
                } else {
                    '.'
                }
            })
            .collect();
        out.push_str(&format!("{:08x}  {:<47}  {ascii}\n", i * 16, hex.join(" ")));
    }
    if bytes.len() > MAX {
        out.push_str(&format!("… {} more bytes\n", bytes.len() - MAX));
    }
    out
}

/// Put "(line L, column C)" right after the first line of an error, before
/// any `Detail:` / `Hint:` lines.
fn with_location(message: &str, location: Option<&str>) -> String {
    let Some(loc) = location else {
        return message.to_owned();
    };
    match message.split_once('\n') {
        Some((first, rest)) => format!("{first} ({loc})\n{rest}"),
        None => format!("{message} ({loc})"),
    }
}

/// First line of a statement, shortened for the log.
fn preview(sql: &str) -> String {
    crate::tools::one_line(sql, 120)
}

impl Render for ResultsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.active > 0 && self.sets[self.active - 1].summary.is_none();
        let summary: SharedString = match self.active {
            0 => {
                let failed = self
                    .log
                    .iter()
                    .filter(|e| matches!(e.status, LogStatus::Failed(_)))
                    .count();
                let ran = plural(self.statement_count, "statement");
                if self.statement_count == 0 {
                    "Ready".into()
                } else if failed > 0 && self.skipped > 0 {
                    // e.g. "2 of 4 statements run, 1 failed, 2 skipped".
                    format!(
                        "{} of {} run, {failed} failed, {} skipped",
                        self.statement_count,
                        plural(self.statement_count + self.skipped, "statement"),
                        self.skipped
                    )
                    .into()
                } else if failed > 0 {
                    format!("{ran}, {failed} failed").into()
                } else {
                    ran.into()
                }
            }
            n => {
                let set = &self.sets[n - 1];
                let pending = set.table.read(cx).delegate().pending.count();
                match &set.summary {
                    // Staged edits outrank an older "changes saved".
                    Some(_) if pending > 0 => {
                        let rows = set.table.read(cx).delegate().data.len();
                        format!(
                            "{} · {} not saved",
                            plural(rows, "row"),
                            plural(pending, "change")
                        )
                        .into()
                    }
                    Some(summary) => summary.clone(),
                    None => "Running…".into(),
                }
            }
        };

        v_flex()
            .size_full()
            .child(self.render_tabs(cx))
            .child(div().flex_1().min_h_0().map(|this| match self.active {
                0 => this.child(self.render_log(cx)).into_any_element(),
                n => this.child(self.render_grid(n - 1, cx)).into_any_element(),
            }))
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .when(running, |row| {
                        row.child(Spinner::new().xsmall().color(cx.theme().primary))
                    })
                    .child(summary),
            )
    }
}

pub fn render_grid_skeleton(cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let widths = [px(70.), px(160.), px(220.), px(140.), px(110.)];
    v_flex()
        .size_full()
        .p_3()
        .gap_2p5()
        .child(
            h_flex()
                .gap_3()
                .pb_2()
                .border_b_1()
                .border_color(theme.border)
                .children(
                    widths
                        .iter()
                        .map(|w| Skeleton::new().w(*w).h(px(14.)).rounded_sm()),
                ),
        )
        .children((0..8).map(|row| {
            h_flex()
                .gap_3()
                .children(widths.iter().enumerate().map(|(col, w)| {
                    let factor = if (row + col) % 3 == 0 { 0.7 } else { 0.9 };
                    Skeleton::new()
                        .secondary()
                        .w(px(f32::from(*w) * factor))
                        .h(px(12.))
                        .rounded_sm()
                }))
        }))
}

/// Unwrap trivial `SELECT * FROM (SELECT * FROM t) _rowlens_q ...` wrappers
/// and format the SQL cleanly for display in the editor.
pub fn clean_display_sql(sql: &str, dialect: Dialect) -> String {
    let trimmed = sql.trim();
    let unwrapped = if let Some(after_open) = trimmed.strip_prefix("SELECT * FROM (")
        && let Some((inner, rest)) = after_open.split_once(") _rowlens_q")
    {
        let inner = inner.trim();
        let upper = inner.to_ascii_uppercase();
        let rest_upper = rest.trim_start().to_ascii_uppercase();
        let is_simple = upper.starts_with("SELECT * FROM ")
            && !upper.contains(" GROUP BY ")
            && !upper.contains(" HAVING ")
            && !upper.contains(" LIMIT ")
            && !upper.contains(" JOIN ")
            && !upper.contains(" UNION ");
        let inner_where = upper.contains(" WHERE ");
        let inner_order = upper.contains(" ORDER BY ");
        let rest_where = rest_upper.starts_with("WHERE ");
        let rest_order = rest_upper.contains("ORDER BY ");
        // The outer clauses can be appended as-is when they don't repeat a
        // clause the inner query already has.
        let mergeable = is_simple
            && !(inner_where && rest_where)
            && !(inner_order && (rest_where || rest_order));
        if mergeable {
            format!("{inner}{rest}")
        } else {
            trimmed.to_string()
        }
    } else {
        trimmed.to_string()
    };
    rowlens_sql::format_sql(&unwrapped, dialect, &rowlens_sql::FormatOptions::default())
}

/// `1 row`, `2 rows`, `20,000 rows`.
pub fn plural<N>(n: N, noun: &str) -> String
where
    N: Copy + std::fmt::Display + PartialEq + From<u8>,
{
    if n == N::from(1) {
        return format!("1 {noun}");
    }
    let n = n.to_string();
    let n = n.parse().map_or(n, crate::data_tools::group_digits);
    format!("{n} {noun}s")
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_group_their_digits() {
        assert_eq!(super::plural(1, "row"), "1 row");
        assert_eq!(super::plural(999, "row"), "999 rows");
        assert_eq!(super::plural(20000, "row"), "20,000 rows");
        assert_eq!(super::plural(1234567, "row"), "1,234,567 rows");
    }

    #[test]
    fn clean_display_sql_unwraps_and_formats_plain_table_queries() {
        let raw = "SELECT * FROM (\nSELECT * FROM \"public\".\"articles\"\n) _rowlens_q WHERE \"source_id\" IN ('2') LIMIT 500";
        let out = super::clean_display_sql(raw, rowlens_sql::Dialect::Postgres);
        assert!(!out.contains("_rowlens_q"));
        assert!(out.contains("SELECT *"));
        assert!(out.contains("FROM \"public\".\"articles\""));
        assert!(out.contains("WHERE \"source_id\" IN ('2')"));
        assert!(out.contains("LIMIT 500"));
    }

    #[test]
    fn clean_display_sql_unwraps_where_bar_filters() {
        let raw = "SELECT * FROM (SELECT * FROM \"public\".\"orders\" WHERE customer_id = 5) _rowlens_q LIMIT 500";
        let out = super::clean_display_sql(raw, rowlens_sql::Dialect::Postgres);
        assert!(!out.contains("_rowlens_q"), "{out}");
        assert!(out.contains("WHERE customer_id = 5"), "{out}");
        assert!(out.contains("LIMIT 500"), "{out}");

        let raw = "SELECT * FROM (SELECT * FROM t WHERE a = 1 ORDER BY id DESC) _rowlens_q LIMIT 100 OFFSET 200";
        let out = super::clean_display_sql(raw, rowlens_sql::Dialect::Postgres);
        assert!(!out.contains("_rowlens_q"), "{out}");

        // Both levels filter: keep the wrapper rather than produce two WHEREs.
        let raw =
            "SELECT * FROM (SELECT * FROM t WHERE a = 1) _rowlens_q WHERE \"b\" = 2 LIMIT 500";
        let out = super::clean_display_sql(raw, rowlens_sql::Dialect::Postgres);
        assert!(out.contains("_rowlens_q"), "{out}");
    }
    use rowlens_core::Value;

    use super::{hex_dump, preview, raw_text, viewer_text, with_location};

    #[test]
    fn location_goes_after_the_first_line() {
        assert_eq!(
            with_location("bad", Some("line 1, column 2")),
            "bad (line 1, column 2)"
        );
        assert_eq!(
            with_location("bad\nHint: x", Some("line 3, column 1")),
            "bad (line 3, column 1)\nHint: x"
        );
        assert_eq!(with_location("bad", None), "bad");
    }

    #[test]
    fn previews_are_single_line_and_short() {
        assert_eq!(
            preview("SELECT *\n  FROM t\n WHERE x"),
            "SELECT * FROM t WHERE x"
        );
        let long = "x".repeat(200);
        assert_eq!(preview(&long).chars().count(), 121);
    }

    #[test]
    fn quick_values_follow_the_column_type() {
        use super::{Dialect, quick_values};
        let labels = |ty: &str, d| {
            quick_values(ty, d)
                .into_iter()
                .map(|(l, _)| l)
                .collect::<Vec<_>>()
        };
        assert_eq!(labels("bool", Dialect::Postgres), ["true", "false", "NULL"]);
        assert_eq!(
            quick_values("bool", Dialect::MySql)[0].1.as_deref(),
            Some("1")
        );
        assert_eq!(labels("timestamptz", Dialect::Postgres), ["Now", "NULL"]);
        assert_eq!(labels("date", Dialect::Postgres), ["Today", "NULL"]);
        assert_eq!(labels("uuid", Dialect::Postgres), ["New UUID", "NULL"]);
        assert_eq!(labels("text", Dialect::Postgres), ["NULL"]);
    }

    #[test]
    fn structured_values_are_checked_before_staging() {
        use super::{ViewerKind, structured_input, viewer_kind};
        assert_eq!(viewer_kind("jsonb", &Value::Null), ViewerKind::Json);
        assert_eq!(viewer_kind("_int4", &Value::Null), ViewerKind::Array);
        assert_eq!(viewer_kind("text[]", &Value::Null), ViewerKind::Array);
        assert_eq!(viewer_kind("text", &Value::Null), ViewerKind::Plain);
        assert!(structured_input(ViewerKind::Json, "{oops").is_err());
        assert_eq!(
            structured_input(ViewerKind::Json, " {\"a\":1} ").unwrap(),
            "{\"a\":1}"
        );
        assert_eq!(
            structured_input(ViewerKind::Array, r#"["a b", null, 3]"#).unwrap(),
            r#"{"a b",NULL,3}"#
        );
        assert_eq!(
            structured_input(ViewerKind::Array, "{1,2}").unwrap(),
            "{1,2}"
        );
        assert!(structured_input(ViewerKind::Array, "1,2").is_err());
    }

    #[test]
    fn clipboard_and_viewer_text() {
        assert_eq!(raw_text(&Value::Null), "");
        assert_eq!(raw_text(&Value::Bytes(vec![0xab, 0x01])), "0xab01");
        assert_eq!(
            viewer_text(&Value::Json("{\"a\":1}".into())),
            "{\n  \"a\": 1\n}"
        );
        assert_eq!(
            hex_dump(b"Hello, world!\x00\x01\x02\x03"),
            "00000000  48 65 6c 6c 6f 2c 20 77 6f 72 6c 64 21 00 01 02  Hello, world!...\n\
             00000010  03                                               .\n"
        );
    }
}
