//! Status colors as text and WCAG contrast calculation.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, Rgba};

const MIN_CONTRAST: f32 = 5.;

/// `color` as text on the window background.
#[allow(dead_code)]
pub fn text(color: Hsla, cx: &App) -> Hsla {
    readable(color, cx.theme().background)
}

/// `color` as text on a tint of itself (`opacity`), such as a badge.
#[allow(dead_code)]
pub fn text_on_tint(color: Hsla, opacity: f32, cx: &App) -> Hsla {
    readable(color, cx.theme().background.blend(color.opacity(opacity)))
}

#[allow(dead_code)]
fn readable(color: Hsla, background: Hsla) -> Hsla {
    let step = if luminance(background) > 0.18 {
        -0.02
    } else {
        0.02
    };
    let mut color = color;
    while contrast(color, background) < MIN_CONTRAST && (0.0..=1.0).contains(&(color.l + step)) {
        color.l += step;
    }
    color
}

pub(crate) fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// WCAG relative luminance.
fn luminance(color: Hsla) -> f32 {
    let c = Rgba::from(color);
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}
