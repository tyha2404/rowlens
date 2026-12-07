//! Ends GNOME's launch notification when the app runs under X11 / XWayland.
//!
//! GPUI's X11 backend does nothing with the `DESKTOP_STARTUP_ID` the launcher
//! gives us, so the launch spinner would run until it times out. Two things are
//! done with it:
//!
//! - the startup-notification protocol's own completion: a `remove: ID=…`
//!   message broadcast on the root window (`_NET_STARTUP_INFO`), which is what
//!   `sn_launchee_context_complete` sends. This works whenever it is sent, which
//!   matters because GPUI maps the window *before* it calls our window-building
//!   closure, and the window manager only reads `_NET_STARTUP_ID` of a window
//!   when it is mapped;
//! - `_NET_STARTUP_ID` on the window, for window managers that look at it later.
//!
//! On Wayland GPUI uses xdg-activation itself and this does nothing.

use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt as _, EventMask, PropMode};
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
        let (conn, screen) = RustConnection::connect(None)?;
        let root = conn.setup().roots[screen].root;
        let atom = |name: &[u8]| -> Result<u32, Box<dyn std::error::Error>> {
            Ok(conn.intern_atom(false, name)?.reply()?.atom)
        };
        let net_startup_id = atom(b"_NET_STARTUP_ID")?;
        let utf8 = atom(b"UTF8_STRING")?;
        let info_begin = atom(b"_NET_STARTUP_INFO_BEGIN")?;
        let info = atom(b"_NET_STARTUP_INFO")?;

        conn.change_property8(
            PropMode::REPLACE,
            window_id,
            net_startup_id,
            utf8,
            id.as_bytes(),
        )?;
        for (i, chunk) in startup_info_chunks(&format!("remove: ID={}", quote(&id)))
            .into_iter()
            .enumerate()
        {
            let event = ClientMessageEvent::new(
                8,
                window_id,
                if i == 0 { info_begin } else { info },
                chunk,
            );
            conn.send_event(false, root, EventMask::PROPERTY_CHANGE, event)?;
        }
        conn.flush()?;
        Ok(())
    })();
    match result {
        Ok(()) => tracing::info!("startup notification completed for {id}"),
        Err(e) => tracing::warn!("could not complete the startup notification: {e}"),
    }
}

/// A startup id as a message value: quoted when it holds spaces, quotes or
/// backslashes, as the startup-notification spec asks.
fn quote(id: &str) -> String {
    if id.chars().any(|c| c == ' ' || c == '"' || c == '\\') {
        let escaped: String = id
            .chars()
            .flat_map(|c| match c {
                '"' | '\\' => vec!['\\', c],
                c => vec![c],
            })
            .collect();
        format!("\"{escaped}\"")
    } else {
        id.to_owned()
    }
}

/// `message` plus its terminating NUL, cut into the 20-byte pieces a client
/// message holds (the last one padded with NULs).
fn startup_info_chunks(message: &str) -> Vec<[u8; 20]> {
    let mut bytes = message.as_bytes().to_vec();
    bytes.push(0);
    bytes
        .chunks(20)
        .map(|c| {
            let mut chunk = [0u8; 20];
            chunk[..c.len()].copy_from_slice(c);
            chunk
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{quote, startup_info_chunks};

    #[test]
    fn message_is_cut_into_nul_terminated_20_byte_chunks() {
        let chunks = startup_info_chunks("remove: ID=gnome-shell/Rowlens/1-2_TIME3");
        assert_eq!(chunks.len(), 3);
        let joined: Vec<u8> = chunks.concat();
        let end = joined.iter().position(|b| *b == 0).unwrap();
        assert_eq!(&joined[..end], b"remove: ID=gnome-shell/Rowlens/1-2_TIME3");
        assert!(joined[end..].iter().all(|b| *b == 0));
        // An exact multiple of 20 still gets its NUL, in a chunk of its own.
        assert_eq!(startup_info_chunks(&"a".repeat(20)).len(), 2);
    }

    #[test]
    fn ids_are_quoted_only_when_needed() {
        assert_eq!(
            quote("gnome-shell/Rowlens/8781-20-h_TIME1"),
            "gnome-shell/Rowlens/8781-20-h_TIME1"
        );
        assert_eq!(quote("a b\"c"), "\"a b\\\"c\"");
    }
}
