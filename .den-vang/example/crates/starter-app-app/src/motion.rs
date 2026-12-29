//! Short, shared animations respecting the OS reduced-motion setting.

use std::time::Duration;

use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::*;

const TAB_SWITCH: Duration = Duration::from_millis(160);

/// Fade `el` in when `key` is first rendered.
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
