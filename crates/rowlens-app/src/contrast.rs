//! Status colors as text. The theme's green, amber and red are made for fills
//! and dots; as small text on a light background they are too pale to read.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, Rgba};

/// WCAG AA for normal text is 4.5. The margin covers the slightly different
/// backgrounds of bars, side panels and hovered rows.
const MIN_CONTRAST: f32 = 5.;

/// `color` as text on the window background.
pub fn text(color: Hsla, cx: &App) -> Hsla {
    readable(color, cx.theme().background)
}

/// `color` as text on a tint of itself (`opacity`), such as a badge.
pub fn text_on_tint(color: Hsla, opacity: f32, cx: &App) -> Hsla {
    readable(color, cx.theme().background.blend(color.opacity(opacity)))
}

/// `color`, darkened on a light background or lightened on a dark one until
/// it can be read. The hue stays.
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

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, rgb};

    use super::{MIN_CONTRAST, contrast, readable};

    #[test]
    fn status_colors_are_readable_on_light_and_dark() {
        for background in [0xffffff, 0xf5f5f5, 0x0a0a0a, 0x262626] {
            for color in [0x22c55e, 0xeab308, 0xf59e0b, 0xef4444, 0x3b82f6] {
                let color = Hsla::from(rgb(color));
                let plain = Hsla::from(rgb(background));
                for bg in [plain, plain.blend(color.opacity(0.15))] {
                    let text = readable(color, bg);
                    assert!(contrast(text, bg) >= MIN_CONTRAST, "{color:?} on {bg:?}");
                    assert_eq!(text.h, color.h, "the hue stays");
                }
            }
        }
    }

    #[test]
    fn a_readable_color_is_left_alone() {
        let (black, white) = (Hsla::from(rgb(0x000000)), Hsla::from(rgb(0xffffff)));
        assert_eq!(readable(black, white), black);
    }
}
