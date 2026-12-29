//! Linux session fixes that must run before the first window is created.

use std::ffi::OsString;
use std::os::unix::fs::FileTypeExt as _;
use std::path::Path;

#[cfg(target_os = "linux")]
pub fn ensure_wayland_display() {
    if std::env::var("STARTER_APP_BACKEND").is_ok_and(|v| v.eq_ignore_ascii_case("x11")) {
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
    eprintln!(
        "starter-app: WAYLAND_DISPLAY was not set in a Wayland session; using {}",
        display.to_string_lossy()
    );
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn wayland_display_to_set(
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
