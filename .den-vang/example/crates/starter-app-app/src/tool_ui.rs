//! Shared layout for tool/task views: heading, body, and footer.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

pub(crate) fn tool_page(
    title: &str,
    content: AnyElement,
    status: &str,
    primary: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let fg = theme.foreground;
    let muted = theme.muted_foreground;
    let border = theme.border;

    v_flex()
        .size_full()
        .min_h_0()
        .p_4()
        .gap_3()
        .text_color(fg)
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_owned()),
        )
        .child(div().flex_1().min_h_0().child(content))
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .pt_2()
                .border_t_1()
                .border_color(border)
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(status.to_owned()),
                )
                .children(primary),
        )
        .into_any_element()
}
