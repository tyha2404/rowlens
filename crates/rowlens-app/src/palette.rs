//! The command palette (`Cmd+Shift+P`) and Quick Open (`Cmd+P`): one search
//! box over a list of things to run or open, fuzzy-matched on every
//! keystroke (IME composition included, see [`crate::live_input`]).
//!
//! Up / Down move the selection, Enter runs it, Esc closes. Both dialogs are
//! this view; they differ only in the items [`crate::workspace`] hands over.

use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::fuzzy;
use rowlens_sql::Catalog;

/// Rows shown at most; the rest is reached by typing more.
const MAX_ROWS: usize = 100;
const WIDTH: f32 = 600.;
const LIST_MAX_HEIGHT: f32 = 380.;

/// What picking an item does. Runs after the palette has closed, so focus is
/// back where it was.
pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub struct PaletteItem {
    /// The main text, matched first.
    pub label: String,
    /// Context shown after the label (a connection, a menu), also matched.
    pub detail: String,
    /// The shortcut, when the item has one.
    pub hint: String,
    pub run: Run,
}

impl PaletteItem {
    pub fn new(
        label: impl Into<String>,
        detail: impl Into<String>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
            hint: String::new(),
            run: Rc::new(run),
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }
}

/// Indices into `items` that match `query`, best first (all of them, in
/// order, for an empty query).
pub fn matching(query: &str, items: &[PaletteItem]) -> Vec<usize> {
    let keys: Vec<String> = items
        .iter()
        .map(|i| format!("{} {}", i.label, i.detail))
        .collect();
    fuzzy::rank(query, &keys)
}

pub struct Palette {
    query: Entity<InputState>,
    items: Vec<PaletteItem>,
    shown: Vec<usize>,
    /// The search text `shown` was computed for.
    applied: String,
    selected: usize,
    scroll: ScrollHandle,
    /// Shown when there is nothing to search at all.
    nothing: SharedString,
    focused: bool,
    _subscriptions: Vec<Subscription>,
}

impl Palette {
    pub fn new(
        items: Vec<PaletteItem>,
        placeholder: &str,
        nothing: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = placeholder.to_owned();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscriptions = vec![
            crate::live_input::on_text_change(&query, window, cx, |this, _, _, cx| {
                this.refilter(cx)
            }),
            cx.subscribe_in(&query, window, |this, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.run_selected(window, cx);
                }
            }),
        ];
        let mut this = Self {
            query,
            items,
            shown: Vec::new(),
            applied: String::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            nothing: nothing.to_owned().into(),
            focused: false,
            _subscriptions: subscriptions,
        };
        this.shown = matching("", &this.items);
        this.shown.truncate(MAX_ROWS);
        this
    }

    /// Bring the list up to date with the search box. Done on every use, not
    /// only on change events, so a key pressed right after typing never acts
    /// on a stale list.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        if query == self.applied {
            return;
        }
        self.shown = matching(&query, &self.items);
        self.shown.truncate(MAX_ROWS);
        self.applied = query;
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.refilter(cx);
        let n = self.shown.len();
        if n == 0 {
            return;
        }
        self.selected = if forward {
            (self.selected + 1) % n
        } else {
            (self.selected + n - 1) % n
        };
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn run_at(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.refilter(cx);
        let Some(item) = self.shown.get(row).and_then(|&i| self.items.get(i)) else {
            return;
        };
        let run = item.run.clone();
        window.close_dialog(cx);
        // Closing hands focus back to what had it; run once that has settled.
        window.defer(cx, move |window, cx| run(window, cx));
    }

    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_at(self.selected, window, cx);
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            self.query.update(cx, |i, cx| i.focus(window, cx));
        }
        self.refilter(cx);
        let theme = cx.theme().clone();
        let this = cx.entity();

        let rows: Vec<AnyElement> = if self.shown.is_empty() {
            let text = if self.items.is_empty() {
                self.nothing.clone()
            } else {
                "No match".into()
            };
            vec![
                div()
                    .px_2()
                    .py_2()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(text)
                    .into_any_element(),
            ]
        } else {
            self.shown
                .iter()
                .enumerate()
                .map(|(row, &ix)| {
                    let item = &self.items[ix];
                    let selected = row == self.selected;
                    let this = this.clone();
                    div()
                        .id(("palette-row", row))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_sm()
                        .when(selected, |d| {
                            d.bg(theme.accent).text_color(theme.accent_foreground)
                        })
                        .when(!selected, |d| d.hover(|s| s.bg(theme.accent.opacity(0.5))))
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(300.))
                                .truncate()
                                .child(item.label.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(item.detail.clone()),
                        )
                        .when(!item.hint.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(item.hint.clone()),
                            )
                        })
                        .on_click(move |_, window, cx| {
                            this.update(cx, |p, cx| p.run_at(row, window, cx))
                        })
                        .into_any_element()
                })
                .collect()
        };

        v_flex()
            .w_full()
            .gap_1()
            // The input would move its caret on Up / Down: take them first.
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.step(false, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.step(true, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .px_1p5()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        Input::new(&self.query)
                            .small()
                            .prefix(Icon::new(IconName::Search).text_color(theme.muted_foreground))
                            .cleanable(true)
                            .p_0()
                            .appearance(false),
                    ),
            )
            .child(
                v_flex()
                    .id("palette-rows")
                    .max_h(px(LIST_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
    }
}

/// Open a palette as a dialog.
pub fn open(
    items: Vec<PaletteItem>,
    placeholder: &str,
    nothing: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let palette = cx.new(|cx| Palette::new(items, placeholder, nothing, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .w(px(WIDTH))
            .margin_top(px(72.))
            .close_button(false)
            .child(palette.clone())
    });
}

/// `(schema, table, is_view)` of every loaded table of `catalog`, schemas
/// that have not been loaded yet left out.
pub fn catalog_tables(catalog: &Catalog) -> Vec<(String, String, bool)> {
    catalog
        .schemas
        .iter()
        .flat_map(|schema| {
            schema
                .tables
                .iter()
                .flatten()
                .map(|t| (schema.name.clone(), t.name.clone(), t.view))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use rowlens_sql::{Catalog, SchemaMeta, TableMeta};

    // Not `super::*`: it would bring in gpui's own `test` attribute, which
    // then shadows the built-in `#[test]` and recurses.
    use super::{PaletteItem, catalog_tables, matching};

    fn item(label: &str, detail: &str) -> PaletteItem {
        PaletteItem::new(label, detail, |_, _| {})
    }

    #[test]
    fn matches_the_label_and_the_detail() {
        let items = [
            item("orders", "shop · public"),
            item("users", "shop · public"),
            item("orders", "blog · public"),
        ];
        assert_eq!(matching("", &items), [0, 1, 2]);
        assert_eq!(matching("users", &items), [1]);
        assert_eq!(matching("orders blog", &items), [2], "detail narrows it");
    }

    #[test]
    fn catalog_tables_skips_unloaded_schemas() {
        let catalog = Catalog {
            default_schema: Some("public".into()),
            schemas: vec![
                SchemaMeta {
                    name: "public".into(),
                    tables: Some(vec![
                        TableMeta {
                            name: "orders".into(),
                            view: false,
                            columns: vec![],
                        },
                        TableMeta {
                            name: "order_totals".into(),
                            view: true,
                            columns: vec![],
                        },
                    ]),
                },
                SchemaMeta {
                    name: "audit".into(),
                    tables: None,
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            catalog_tables(&catalog),
            [
                ("public".to_owned(), "orders".to_owned(), false),
                ("public".to_owned(), "order_totals".to_owned(), true),
            ]
        );
    }
}

#[cfg(test)]
mod ui_tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Entity, TestAppContext, WindowHandle, WindowOptions, px, size,
    };

    use super::{Palette, PaletteItem};

    fn open(
        cx: &mut TestAppContext,
        items: Vec<PaletteItem>,
    ) -> (WindowHandle<Root>, Entity<Palette>) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: Default::default(),
                    size: size(px(800.), px(600.)),
                })),
                ..Default::default()
            };
            let (window, view) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Palette::new(items, "Search…", "Nothing here", window, cx))
            })
            .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        })
    }

    fn recording(names: &[&str], log: &Rc<RefCell<Vec<String>>>) -> Vec<PaletteItem> {
        names
            .iter()
            .map(|n| {
                let (name, log) = (n.to_string(), log.clone());
                PaletteItem::new(*n, "", move |_, _| log.borrow_mut().push(name.clone()))
            })
            .collect()
    }

    fn shown(palette: &Entity<Palette>, cx: &gpui_kit::App) -> Vec<String> {
        let p = palette.read(cx);
        p.shown.iter().map(|&i| p.items[i].label.clone()).collect()
    }

    #[gpui_kit::test]
    fn typing_narrows_the_list_and_enter_runs_the_top_match(cx: &mut TestAppContext) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let items = recording(&["New Console", "Run Statement", "Run Script"], &log);
        let (handle, palette) = open(cx, items);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx); // the search box takes focus
            assert_eq!(shown(&palette, cx).len(), 3);
            window.input("run sc", cx);
            window.render_frame(cx);
            assert_eq!(shown(&palette, cx), ["Run Script"]);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*log.borrow(), ["Run Script"]);
    }

    #[gpui_kit::test]
    fn arrow_keys_move_the_selection_and_wrap(cx: &mut TestAppContext) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let items = recording(&["a", "b", "c"], &log);
        let (handle, palette) = open(cx, items);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.press("down", cx);
            window.press("down", cx);
            assert_eq!(palette.read(cx).selected, 2);
            window.press("down", cx);
            assert_eq!(palette.read(cx).selected, 0, "wraps to the first");
            window.press("up", cx);
            assert_eq!(palette.read(cx).selected, 2, "and back to the last");
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*log.borrow(), ["c"]);
    }

    #[gpui_kit::test]
    fn no_match_runs_nothing_and_typing_resets_the_selection(cx: &mut TestAppContext) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let items = recording(&["alpha", "beta"], &log);
        let (handle, palette) = open(cx, items);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.press("down", cx);
            assert_eq!(palette.read(cx).selected, 1);
            window.input("zzz", cx);
            window.render_frame(cx);
            assert!(shown(&palette, cx).is_empty());
            assert_eq!(
                palette.read(cx).selected,
                0,
                "a new search starts at the top"
            );
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            log.borrow().is_empty(),
            "Enter on an empty list does nothing"
        );
    }
}
