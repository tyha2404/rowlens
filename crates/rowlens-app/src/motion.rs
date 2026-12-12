//! Small, shared animations. Durations live here so the app moves at one
//! pace. GPUI's animation element adopts the final value on its first frame
//! when the system asks for reduced motion, so nothing here needs a switch.

use std::time::Duration;

use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::*;

/// A new tab's content: quick enough not to feel like a wait.
const TAB_SWITCH: Duration = Duration::from_millis(160);
/// A new line in the console's Output log.
const LOG_ENTER: Duration = Duration::from_millis(180);
/// A tree row appearing.
const REVEAL: Duration = Duration::from_millis(170);
/// A connection's state dot changing colour.
const DOT_CHANGE: Duration = Duration::from_millis(260);

/// Fade `el` in when `key` is first rendered. The same `key` never replays,
/// so a different one (a new tab, a new state) is what triggers the motion.
pub fn tab_enter<E>(key: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(
        key,
        Animation::new(TAB_SWITCH).with_easing(ease_out_cubic),
        |el, t| el.opacity(0.35 + 0.65 * t),
    )
}

/// Slide an Output line up a few pixels while it fades in.
pub fn log_enter<E>(key: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(
        key,
        Animation::new(LOG_ENTER).with_easing(ease_out_cubic),
        |el, t| el.relative().top(px(5. * (1. - t))).opacity(t),
    )
}

/// Fade a state dot's fill in from nothing when its state changes.
pub fn dot_change<E>(key: impl Into<ElementId>, el: E) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(
        key,
        Animation::new(DOT_CHANGE).with_easing(ease_out_cubic),
        |el, t| el.opacity(t),
    )
}

/// A tree row that just appeared fades in; any other row is left as it is.
pub fn reveal<E>(key: Option<SharedString>, el: E) -> AnyElement
where
    E: IntoElement + Styled + 'static,
{
    match key {
        Some(key) => el
            .with_animation(
                key,
                Animation::new(REVEAL).with_easing(ease_out_cubic),
                |el, t| el.opacity(t),
            )
            .into_any_element(),
        None => el.into_any_element(),
    }
}
