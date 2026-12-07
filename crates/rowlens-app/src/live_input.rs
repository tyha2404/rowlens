//! Search boxes that react to every keystroke, including IME input.
//!
//! `InputEvent::Change` is not emitted while text is still being composed
//! (Vietnamese Telex/VNI, Chinese, Japanese…): the box only reports the text
//! once the composition is committed with space or Enter. The input does
//! notify its observers on each edit though, and its value already holds the
//! text being composed, so a filter listens for that and compares the value.

use gpui_kit::component::input::InputState;
use gpui_kit::*;

/// Call `on_change` whenever the text of `input` changes, as it is typed
/// (composition included) or set from code.
pub fn on_text_change<T: 'static>(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<T>,
    mut on_change: impl FnMut(&mut T, &Entity<InputState>, &mut Window, &mut Context<T>) + 'static,
) -> Subscription {
    let mut last = input.read(cx).value();
    cx.observe_in(input, window, move |this, input, window, cx| {
        let now = input.read(cx).value();
        if now != last {
            last = now;
            on_change(this, &input, window, cx);
        }
    })
}
