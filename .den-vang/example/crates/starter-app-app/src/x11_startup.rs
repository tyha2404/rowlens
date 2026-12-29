//! Ends GNOME's launch notification when the app runs under X11 / XWayland.

#[cfg(target_os = "linux")]
pub fn finish_startup_notification(window: &gpui_kit::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt as _, EventMask, PropMode};
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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
