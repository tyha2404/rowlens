//! Helpers shared by the UI tests.

/// Point the config directory at an empty temporary one, once for the whole
/// test run. Views read (and write) connections, settings and consoles when
/// they are created: that must never be the real configuration.
pub fn isolate_config_dir() {
    static CONFIG: std::sync::Once = std::sync::Once::new();
    CONFIG.call_once(|| {
        // One fixed directory, emptied each run: no leftovers pile up.
        let dir = std::env::temp_dir().join("rowlens-ui-test");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("temp config dir");
        // SAFETY: runs once, before any view of the test run exists; the
        // tests only read this variable through `rowlens_config::config_dir`.
        unsafe { std::env::set_var("ROWLENS_CONFIG_DIR", dir) };
    });
}

/// Tests that save connections share one config directory, and the store
/// writes through a temporary file: run those one at a time. Hold the guard
/// for the whole test.
pub fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that failed while holding it must not fail the others.
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
