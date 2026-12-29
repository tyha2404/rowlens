//! Horizontal tab strip with drag-to-reorder, close buttons, and always-visible `+`.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::*;

use crate::pointer::PointerExt as _;

const TAB_MAX_WIDTH: f32 = 240.0;

#[derive(Clone)]
pub(crate) struct DraggedTab {
    pub index: usize,
    pub title: SharedString,
}

struct TabDragPreview(SharedString);

impl Render for TabDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .max_w(px(TAB_MAX_WIDTH))
            .truncate()
            .px_3()
            .py_1()
            .text_sm()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .shadow_md()
            .child(self.0.clone())
    }
}

pub(crate) struct TabEntry<'a> {
    pub id: u64,
    pub title: &'a str,
    pub active: bool,
}

pub(crate) fn render_tabs_bar<V: 'static>(
    entries: &[TabEntry<'_>],
    tab_scroll: &ScrollHandle,
    cx: &mut Context<V>,
    on_select: fn(&mut V, usize, &mut Window, &mut Context<V>),
    on_close: fn(&mut V, usize, &mut Window, &mut Context<V>),
    on_move: fn(&mut V, usize, usize, &mut Window, &mut Context<V>),
    on_new: fn(&mut V, &mut Window, &mut Context<V>),
) -> impl IntoElement {
    let theme = cx.theme();
    let tab_bar_bg = theme.tab_bar;
    let active_bg = theme.tab_active;
    let border = theme.border;
    let fg = theme.foreground;
    let muted_fg = theme.tab_foreground;
    let accent = theme.primary;

    h_flex()
        .id("tabs-bar")
        .w_full()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .bg(tab_bar_bg)
        .border_b_1()
        .border_color(border)
        .child(
            h_flex()
                .id("tabs-scroll")
                .test_support()
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .track_scroll(tab_scroll)
                .items_center()
                .gap_1()
                .children(entries.iter().enumerate().map(|(ix, entry)| {
                    let title: SharedString = entry.title.to_owned().into();
                    let drag_title = title.clone();
                    let is_active = entry.active;
                    h_flex()
                        .id(("tab", ix))
                        .test_support()
                        .flex_shrink_0()
                        .max_w(px(TAB_MAX_WIDTH))
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(if is_active { accent } else { border })
                        .bg(if is_active { active_bg } else { tab_bar_bg })
                        .text_color(if is_active { fg } else { muted_fg })
                        .text_sm()
                        .pointer_if(true)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_select(this, ix, window, cx);
                        }))
                        .on_drag(
                            DraggedTab {
                                index: ix,
                                title: drag_title,
                            },
                            |drag: &DraggedTab, _, _, cx| {
                                cx.new(|_| TabDragPreview(drag.title.clone()))
                            },
                        )
                        .drag_over::<DraggedTab>(move |style, _, _, _| style.border_color(accent))
                        .on_drop(cx.listener(move |this, drag: &DraggedTab, window, cx| {
                            on_move(this, drag.index, ix, window, cx);
                        }))
                        .child(
                            div()
                                .id(("tab-title", entry.id))
                                .min_w_0()
                                .truncate()
                                .child(title),
                        )
                        .child(
                            Button::new(("close-tab", ix))
                                .icon(IconName::Close)
                                .ghost()
                                .xsmall()
                                .tooltip("Close tab")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    on_close(this, ix, window, cx);
                                })),
                        )
                })),
        )
        .child(
            Button::new("new-tab")
                .icon(IconName::Plus)
                .ghost()
                .small()
                .tooltip("New tab")
                .on_click(cx.listener(move |this, _, window, cx| {
                    on_new(this, window, cx);
                })),
        )
}
