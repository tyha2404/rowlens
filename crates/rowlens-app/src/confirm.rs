//! Confirmation for actions that cannot be undone: the user types a word
//! (the object or connection name) before the button does anything, so a
//! habitual Enter or a misclick on a context menu cannot drop a table.

use crate::pointer::PointerExt as _;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// What the dialog shows and asks for.
pub struct TypedConfirm {
    pub title: String,
    /// What the decision is about, in one short line (the number of rows).
    pub headline: Option<String>,
    /// Plain-language consequence, e.g. "This cannot be undone."
    pub message: String,
    /// SQL that will run, shown verbatim.
    pub sql: Option<String>,
    /// The text the user must type.
    pub expected: String,
    pub ok_label: String,
}

/// Whether `typed` matches `expected` (surrounding spaces ignored, case
/// kept: `Users` and `users` can be different tables).
pub fn typed_matches(typed: &str, expected: &str) -> bool {
    !expected.is_empty() && typed.trim() == expected
}

/// The SQL of a question, verbatim. A long statement scrolls, so the buttons
/// stay on screen.
pub fn sql_block(sql: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .id("typed-sql")
        .p_2()
        .max_h(px(140.))
        .overflow_y_scroll()
        .rounded_md()
        .bg(cx.theme().muted)
        .font_family(cx.theme().mono_font_family.clone())
        .text_sm()
        .child(sql.into())
        .test_support()
}

/// Open the dialog; `on_ok` runs only once the expected text was typed.
pub fn confirm_typed(
    window: &mut Window,
    cx: &mut App,
    spec: TypedConfirm,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
) {
    let input = cx.new(|cx| InputState::new(window, cx));
    let on_ok = Rc::new(on_ok);
    let spec = Rc::new(spec);
    // Fire at most once (button click and Enter can both arrive).
    let fired = Rc::new(std::cell::Cell::new(false));
    let on_ok = {
        Rc::new(move |window: &mut Window, cx: &mut App| {
            if !fired.replace(true) {
                on_ok(window, cx);
            }
        })
    };
    // Redraw as the user types (so the button enables itself), and let
    // Enter confirm once the text matches; before that Enter does nothing.
    {
        let (spec, on_ok) = (spec.clone(), on_ok.clone());
        window
            .subscribe(
                &input,
                cx,
                move |input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let typed = input.read(cx).value().to_string();
                        if typed_matches(&typed, &spec.expected) {
                            window.close_dialog(cx);
                            on_ok(window, cx);
                        }
                    }
                    _ => cx.refresh_windows(),
                },
            )
            .detach();
    }
    {
        let input = input.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let typed = input.read(cx).value().to_string();
            let ok = typed_matches(&typed, &spec.expected);
            let mono = cx.theme().mono_font_family.clone();
            let confirm = {
                let (input, spec, on_ok) = (input.clone(), spec.clone(), on_ok.clone());
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let typed = input.read(cx).value().to_string();
                    if !typed_matches(&typed, &spec.expected) {
                        window.push_notification(
                            Notification::warning(format!(
                                "Type {} exactly to confirm.",
                                spec.expected
                            )),
                            cx,
                        );
                        return;
                    }
                    window.close_dialog(cx);
                    on_ok(window, cx);
                }
            };
            // The dialog binds Enter to its own Confirm action, which closes
            // it unless this returns false: keep it open until the text
            // matches, so a wrong name + Enter does not throw away the dialog.
            let enter_ok = {
                let (input, spec, on_ok) = (input.clone(), spec.clone(), on_ok.clone());
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let typed = input.read(cx).value().to_string();
                    if !typed_matches(&typed, &spec.expected) {
                        return false;
                    }
                    on_ok(window, cx);
                    true
                }
            };
            dialog
                .on_ok(enter_ok)
                .title(spec.title.clone())
                .w(px(520.))
                .child(
                    v_flex()
                        .gap_2()
                        .when_some(spec.headline.clone(), |this, headline| {
                            this.child(
                                div()
                                    .id("typed-headline")
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(headline)
                                    .test_support(),
                            )
                        })
                        .when_some(spec.sql.clone(), |this, sql| this.child(sql_block(sql, cx)))
                        .child(div().text_sm().child(spec.message.clone()))
                        .child(
                            h_flex()
                                .gap_1()
                                .flex_wrap()
                                .text_sm()
                                .child("Type")
                                .child(
                                    div()
                                        .font_family(mono)
                                        .font_weight(FontWeight::BOLD)
                                        .child(spec.expected.clone()),
                                )
                                .child("to confirm:"),
                        )
                        .child(Input::new(&input).small()),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("typed-cancel")
                                .cursor_pointer()
                                .small()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("typed-ok")
                                .cursor_pointer()
                                .small()
                                .danger()
                                .label(spec.ok_label.clone())
                                .disabled(!ok)
                                .pointer_if(ok)
                                .on_click(confirm),
                        ),
                )
        });
    }
    // Focus the box (not the button), so Enter alone confirms nothing.
    window.defer(cx, move |window, cx| {
        input.update(cx, |i, cx| i.focus(window, cx));
    });
}

#[cfg(test)]
mod tests {
    use super::typed_matches;

    #[test]
    fn must_match_exactly() {
        assert!(typed_matches(" orders ", "orders"));
        assert!(!typed_matches("Orders", "orders"));
        assert!(!typed_matches("order", "orders"));
        assert!(!typed_matches("", ""));
    }
}
