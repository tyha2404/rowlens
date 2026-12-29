//! Bottom status bar: message on the left, version on the right.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

use crate::app_info::APP_VERSION;

pub(crate) fn render_status_bar(message: &str, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let version_text = format!("v{APP_VERSION}");

    h_flex()
        .id("status-bar")
        .test_support()
        .w_full()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_1()
        .bg(theme.tab_bar)
        .border_t_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(
            div()
                .id("status-message")
                .min_w_0()
                .truncate()
                .child(message.to_owned()),
        )
        .child(
            div()
                .id("app-version")
                .test_support()
                .flex_shrink_0()
                .child(version_text),
        )
}
