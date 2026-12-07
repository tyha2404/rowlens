//! GPUI's X11 backend never sets `_NET_STARTUP_ID`, so when the app runs under
//! X11/XWayland GNOME keeps its launch spinner until it times out. This hands
//! the `DESKTOP_STARTUP_ID` the launcher gave us to the window, which ends it.
//! On Wayland GPUI uses xdg-activation itself and this does nothing.

use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub fn finish_startup_notification(window: &Window) {
    // Taken (and removed) so child processes do not inherit it.
    let Some(id) = std::env::var("DESKTOP_STARTUP_ID")
        .ok()
        .filter(|id| !id.is_empty())
    else {
        return;
    };
    // SAFETY: called from the main thread during startup, before other threads read the env.
    unsafe { std::env::remove_var("DESKTOP_STARTUP_ID") };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let window_id = match handle.as_raw() {
        RawWindowHandle::Xcb(h) => h.window.get(),
        RawWindowHandle::Xlib(h) => h.window as u32,
        _ => return,
    };
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let (conn, _) = RustConnection::connect(None)?;
        let net_startup_id = conn.intern_atom(false, b"_NET_STARTUP_ID")?.reply()?.atom;
        let utf8 = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;
        conn.change_property8(
            PropMode::REPLACE,
            window_id,
            net_startup_id,
            utf8,
            id.as_bytes(),
        )?;
        conn.flush()?;
        Ok(())
    })();
    if let Err(e) = result {
        tracing::warn!("could not set _NET_STARTUP_ID: {e}");
    }
}
