//! Mouse cursors for clickable controls.

use gpui_kit::Styled;

#[allow(dead_code)]
pub trait PointerExt: Styled + Sized {
    /// Hand cursor when `enabled`, default arrow otherwise.
    fn pointer_if(self, enabled: bool) -> Self {
        if enabled {
            self.cursor_pointer()
        } else {
            self.cursor_default()
        }
    }
}

impl<T: Styled> PointerExt for T {}
