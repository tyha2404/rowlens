//! The list a dropdown opens: a search box over the options, filtered on
//! every keystroke (IME composition included, see [`crate::live_input`]).
//!
//! Enter picks the first match. Built by [`crate::pick::search_popover`].

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::PopoverState;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::pick::{MENU_MAX_HEIGHT, Options, Source};

/// Matches shown at most; the rest is reached by typing more.
const MAX_ROWS: usize = 300;
const WIDTH: f32 = 260.;

pub type Checked = Rc<dyn Fn(&str, &App) -> bool>;
pub type OnPick = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// The `(value, label)` options whose label or value contains `needle`
/// (case-insensitive, surrounding spaces ignored).
fn filter(values: Vec<(String, String)>, needle: &str) -> Vec<(String, String)> {
    let needle = needle.trim().to_lowercase();
    values
        .into_iter()
        .filter(|(v, l)| {
            needle.is_empty()
                || l.to_lowercase().contains(&needle)
                || v.to_lowercase().contains(&needle)
        })
        .collect()
}

pub struct SearchList {
    query: Entity<InputState>,
    pub(crate) source: Source,
    pub(crate) checked: Checked,
    pub(crate) on_pick: OnPick,
    /// The popover holding this list, closed after a pick.
    pub(crate) popover: Option<Entity<PopoverState>>,
    /// Stay open after a pick (a list of values to toggle).
    pub(crate) keep_open: bool,
    focused: bool,
    retry: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl SearchList {
    pub fn new(
        source: Source,
        checked: Checked,
        on_pick: OnPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search…"));
        let subscriptions = vec![
            crate::live_input::on_text_change(&query, window, cx, |_, _, _, cx| cx.notify()),
            cx.subscribe_in(&query, window, |this, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e
                    && let Some((value, _)) = this.matches(cx).into_iter().next()
                {
                    this.pick(&value, window, cx);
                }
            }),
        ];
        Self {
            query,
            source,
            checked,
            on_pick,
            popover: None,
            keep_open: false,
            focused: false,
            retry: None,
            _subscriptions: subscriptions,
        }
    }

    /// `(value, label)` of the options matching the search box.
    fn matches(&self, cx: &mut Context<Self>) -> Vec<(String, String)> {
        let needle = self.query.read(cx).value().to_string();
        let app: &mut App = cx;
        match (self.source)(app) {
            Options::Ready(values) => filter(values, &needle),
            _ => Vec::new(),
        }
    }

    fn pick(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        (self.on_pick)(value, window, cx);
        if self.keep_open {
            cx.notify();
        } else if let Some(popover) = self.popover.clone() {
            popover.update(cx, |p, cx| p.dismiss(window, cx));
        }
    }
}

impl Render for SearchList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            self.query.update(cx, |i, cx| i.focus(window, cx));
        }
        let theme = cx.theme().clone();
        let needle = self.query.read(cx).value().to_string();
        let app: &mut App = cx;
        let options = (self.source)(app);
        let note = |text: String| {
            div()
                .px_2()
                .py_1()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        match options {
            Options::Ready(values) => {
                let found = filter(values, &needle);
                if found.is_empty() {
                    rows.push(note(if needle.is_empty() {
                        "Nothing to choose from".into()
                    } else {
                        "No match".into()
                    }));
                }
                let more = found.len().saturating_sub(MAX_ROWS);
                for (i, (value, label)) in found.into_iter().take(MAX_ROWS).enumerate() {
                    let checked = (self.checked)(&value, cx);
                    let this = cx.entity();
                    rows.push(
                        div()
                            .id(("search-row", i))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_sm()
                            .hover(|s| s.bg(theme.accent))
                            .child(
                                div()
                                    .w(px(14.))
                                    .when(checked, |d| d.child(Icon::new(IconName::Check).small())),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(label))
                            .on_click(move |_, window, cx| {
                                this.update(cx, |l, cx| l.pick(&value, window, cx))
                            })
                            .into_any_element(),
                    );
                }
                if more > 0 {
                    rows.push(note(format!("{more} more… keep typing to narrow")));
                }
            }
            Options::Loading => {
                rows.push(note("Loading…".into()));
                if self.retry.is_none() {
                    self.retry = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(300))
                            .await;
                        this.update(cx, |this, cx| {
                            this.retry = None;
                            cx.notify();
                        })
                        .ok();
                    }));
                }
            }
            Options::Unavailable(why) => rows.push(note(why)),
        }
        // The same search box as a `Select` list: no frame, a rule below.
        v_flex()
            .w(px(WIDTH))
            .gap_1()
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
                    .id("search-rows")
                    .max_h(px(MENU_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .children(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::filter;

    #[test]
    fn filters_by_label_or_value_ignoring_case() {
        let opts = vec![
            ("public".to_string(), "public".to_string()),
            ("orders".to_string(), "orders  (view)".to_string()),
        ];
        assert_eq!(filter(opts.clone(), "  PUB ").len(), 1);
        assert_eq!(filter(opts.clone(), "view").len(), 1);
        assert_eq!(filter(opts.clone(), "").len(), 2);
        assert!(filter(opts, "zzz").is_empty());
    }
}

#[cfg(test)]
mod ui_tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::component::select::{SearchableVec, Select, SelectState};
    use gpui_kit::component::{IndexPath, Root};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
        TestAppContext, Window, WindowHandle, div, px, size,
    };

    use super::{OnPick, SearchList};
    use crate::pick::{Options, Source};

    fn open<V: Render>(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut gpui_kit::App) -> Entity<V>,
    ) -> (WindowHandle<Root>, Entity<V>) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let options = gpui_kit::WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: Default::default(),
                    size: size(px(640.), px(480.)),
                })),
                ..Default::default()
            };
            let (window, view) = gpui_kit::open_window(options, cx, build).expect("window");
            (window.downcast::<Root>().expect("root"), view)
        })
    }

    fn tables() -> Source {
        Rc::new(|_| Options::plain(["customers", "orders", "order_items", "products"]))
    }

    #[gpui_kit::test]
    fn typing_filters_the_list_at_once_and_enter_picks_the_first_match(cx: &mut TestAppContext) {
        let picked = Rc::new(RefCell::new(Vec::<String>::new()));
        let on_pick: OnPick = {
            let picked = picked.clone();
            Rc::new(move |v, _, _| picked.borrow_mut().push(v.to_owned()))
        };
        let (handle, list) = open(cx, |window, cx| {
            cx.new(|cx| SearchList::new(tables(), Rc::new(|_, _| false), on_pick, window, cx))
        });
        let shown = |list: &Entity<SearchList>, cx: &mut gpui_kit::App| -> Vec<String> {
            list.update(cx, |l, cx| {
                l.matches(cx).into_iter().map(|(v, _)| v).collect()
            })
        };
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx); // the search box takes focus
            assert_eq!(shown(&list, cx).len(), 4);
            window.input("ord", cx);
            window.render_frame(cx);
            assert_eq!(shown(&list, cx), ["orders", "order_items"]);
            window.input("er_", cx);
            window.render_frame(cx);
            assert_eq!(shown(&list, cx), ["order_items"], "narrowed per keystroke");
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*picked.borrow(), ["order_items"]);
    }

    struct Host {
        select: Entity<SelectState<SearchableVec<&'static str>>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                crate::pick::select(&self.select)
                    .id("db")
                    .w(px(crate::pick::TOOLBAR_SELECT_WIDTH)),
            )
        }
    }

    #[gpui_kit::test]
    fn select_dropdowns_have_a_search_box(cx: &mut TestAppContext) {
        let (handle, host) = open(cx, |window, cx| {
            cx.new(|cx| Host {
                select: cx.new(|cx| {
                    SelectState::new(
                        vec!["postgres", "shop", "stats"], // a plain Vec, as the app passes it
                        Some(IndexPath::new(0)),
                        window,
                        cx,
                    )
                    .searchable(true)
                }),
            })
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.within("db").click("input", cx);
            assert_eq!(window.find("db").expanded(), Some(true));
            window.input("sh", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let n = host.read(cx).select.read(cx).visible_count(cx);
            assert_eq!(n, 1, "the visible list is filtered");
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let value = host.read(cx).select.read(cx).selected_value().copied();
            assert_eq!(value, Some("shop"), "typed text found the option");
        })
        .unwrap();
        let _ = Select::<SearchableVec<&str>>::new;
    }

    struct MenuHost {
        picked: Rc<RefCell<Vec<String>>>,
    }

    impl Render for MenuHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let picked = self.picked.clone();
            div()
                .size_full()
                .child(div().w(px(crate::pick::TOOLBAR_SELECT_WIDTH)).child(
                    crate::pick::value_menu(
                        "table-menu",
                        "table",
                        tables(),
                        None,
                        move |value, _, _| picked.borrow_mut().push(value.to_owned()),
                    ),
                ))
        }
    }

    #[gpui_kit::test]
    fn menu_button_opens_a_searchable_list_and_picking_closes_it(cx: &mut TestAppContext) {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let (handle, _) = open(cx, |_, cx| {
            cx.new(|_| MenuHost {
                picked: picked.clone(),
            })
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("table-menu", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.input("prod", cx);
            window.render_frame(cx);
            window.press("enter", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*picked.borrow(), ["products"], "the typed text picked it");
    }
}
