//! Mouse cursors for clickable controls: a hand where a click does something,
//! the plain arrow where the control is disabled.

use gpui_kit::Styled;

pub trait PointerExt: Styled + Sized {
    /// The hand cursor when `enabled`, the default arrow otherwise.
    fn pointer_if(self, enabled: bool) -> Self {
        if enabled {
            self.cursor_pointer()
        } else {
            self.cursor_default()
        }
    }
}

impl<T: Styled> PointerExt for T {}
