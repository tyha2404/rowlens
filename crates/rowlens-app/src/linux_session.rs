//! Linux session fixes that must run before the first window is created.
//!
//! GNOME Shell starts an app as its own child, and in some setups that child
//! gets `DISPLAY` but no `WAYLAND_DISPLAY`, although the session is Wayland.
//! GPUI then falls back to X11 (XWayland). There the launch spinner never
//! ends and the dock cannot tell the window from the launcher (see
//! [`crate::x11_startup`]); under Wayland the window carries its `app_id` and
//! GPUI hands the launcher's `XDG_ACTIVATION_TOKEN` to the compositor, which
//! is what GNOME needs.

use std::ffi::OsString;
use std::os::unix::fs::FileTypeExt as _;
use std::path::Path;

/// Set `WAYLAND_DISPLAY` when the session is Wayland and the variable is
/// missing. `ROWLENS_BACKEND=x11` keeps X11 on purpose.
///
/// Call it first thing in `main`, before any thread is started.
pub fn ensure_wayland_display() {
    if std::env::var("ROWLENS_BACKEND").is_ok_and(|v| v.eq_ignore_ascii_case("x11")) {
        return;
    }
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let Some(display) = wayland_display_to_set(
        set("WAYLAND_DISPLAY").as_ref(),
        std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
        set("XDG_RUNTIME_DIR").as_deref().map(Path::new),
    ) else {
        return;
    };
    // SAFETY: called from the main thread at the start of `main`, before any
    // other thread exists that could read the environment.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &display) };
    // `tracing` is not set up yet; stderr is where an unpackaged run looks.
    eprintln!(
        "rowlens: WAYLAND_DISPLAY was not set in a Wayland session; using {}",
        display.to_string_lossy()
    );
}

/// The value to give a missing `WAYLAND_DISPLAY`: the first of the usual
/// sockets (`wayland-0`, `wayland-1`) found in `runtime_dir`. `None` when the
/// variable is already set, the session is not Wayland, or there is no socket.
fn wayland_display_to_set(
    current: Option<&OsString>,
    session_type: Option<&str>,
    runtime_dir: Option<&Path>,
) -> Option<OsString> {
    if current.is_some() || session_type != Some("wayland") {
        return None;
    }
    let dir = runtime_dir?;
    ["wayland-0", "wayland-1"]
        .into_iter()
        .find(|name| {
            std::fs::symlink_metadata(dir.join(name)).is_ok_and(|m| m.file_type().is_socket())
        })
        .map(OsString::from)
}

#[cfg(test)]
mod tests {
    use super::wayland_display_to_set;
    use std::ffi::OsString;
    use std::os::unix::net::UnixListener;

    #[test]
    fn finds_the_wayland_socket_only_when_the_variable_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            wayland_display_to_set(None, Some("wayland"), Some(dir.path())),
            None,
            "no socket"
        );
        let _listener = UnixListener::bind(dir.path().join("wayland-1")).unwrap();
        // A plain file of that name is not a socket.
        std::fs::write(dir.path().join("wayland-0"), "").unwrap();
        assert_eq!(
            wayland_display_to_set(None, Some("wayland"), Some(dir.path())),
            Some(OsString::from("wayland-1"))
        );
        let set = OsString::from("wayland-0");
        assert_eq!(
            wayland_display_to_set(Some(&set), Some("wayland"), Some(dir.path())),
            None,
            "already set"
        );
        assert_eq!(
            wayland_display_to_set(None, Some("x11"), Some(dir.path())),
            None,
            "not a Wayland session"
        );
        assert_eq!(wayland_display_to_set(None, Some("wayland"), None), None);
    }
}
