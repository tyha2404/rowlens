//! Confirmation dialogs for unsaved work and destructive actions.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Ask before discarding unsaved work in a tab or before quitting with unsaved tabs.
pub(crate) fn ask_discard_unsaved(
    message: String,
    window: &mut Window,
    cx: &mut App,
    on_discard: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    ask_confirm(
        "Close without saving?",
        message,
        "Discard",
        "confirm-discard",
        true,
        window,
        cx,
        on_discard,
    );
}

/// Generic confirmation dialog (`Cancel` + action button).
#[allow(clippy::too_many_arguments)]
pub(crate) fn ask_confirm(
    title: impl Into<String>,
    message: impl Into<String>,
    confirm_label: &'static str,
    confirm_id: &'static str,
    danger: bool,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let title = title.into();
    let message = message.into();
    let on_confirm = Rc::new(std::cell::RefCell::new(Some(on_confirm)));
    window.open_dialog(cx, move |dialog, _, _| {
        let on_confirm = Rc::clone(&on_confirm);
        let btn = Button::new(confirm_id).label(confirm_label).small();
        let btn = if danger { btn.danger() } else { btn.primary() };
        dialog
            .title(title.clone())
            .when(title != message, |d| {
                d.child(div().text_sm().child(message.clone()))
            })
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("confirm-cancel")
                            .label("Cancel")
                            .small()
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(btn.on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        if let Some(cb) = on_confirm.borrow_mut().take() {
                            cb(window, cx);
                        }
                    })),
            )
    });
}
