//! Helpers shared by the UI tests.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::{Root, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, ElementId, Entity, Render, TestAppContext, Window, WindowHandle, px,
    size,
};

/// Point the config directory at an empty temporary one, unique to this test
/// process, so UI tests never touch the user's real configuration or collide
/// across parallel runs.
pub fn isolate_config_dir() {
    static CONFIG: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    CONFIG.get_or_init(|| {
        let dir = tempfile::tempdir().expect("temp config dir");
        // SAFETY: runs once before any view in the test run exists; tests only
        // read this variable through `starter_app_config::config_dir`.
        unsafe { std::env::set_var("STARTER_APP_CONFIG_DIR", dir.path()) };
        dir
    });
}

/// Serialize tests that share the isolated config directory.
#[allow(dead_code)]
pub fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Deterministic gate for holding background work in UI tests without `sleep`.
#[derive(Clone, Default)]
#[allow(dead_code)]
pub struct BackgroundLatch {
    state: Arc<(Mutex<bool>, Condvar)>,
    entered: Arc<AtomicBool>,
}

#[allow(dead_code)]
impl BackgroundLatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Block the background task until `release` is called.
    pub fn pause(&self) {
        self.entered.store(true, Ordering::SeqCst);
        let (lock, cvar) = &*self.state;
        let mut released = lock.lock().unwrap();
        while !*released {
            released = cvar.wait(released).unwrap();
        }
    }

    pub fn is_entered(&self) -> bool {
        self.entered.load(Ordering::SeqCst)
    }

    pub fn release(&self) {
        let (lock, cvar) = &*self.state;
        let mut released = lock.lock().unwrap();
        *released = true;
        cvar.notify_all();
    }
}

/// A view hosted in a GPUI test window.
pub struct AppBench<V> {
    pub window: WindowHandle<Root>,
    pub view: Entity<V>,
}

#[allow(dead_code)]
impl<V: Render> AppBench<V> {
    pub fn open(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> Self {
        Self::open_sized(cx, 1280., 800., build)
    }

    pub fn open_sized(
        cx: &mut TestAppContext,
        width: f32,
        height: f32,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> Self {
        isolate_config_dir();
        cx.executor().allow_parking();
        cx.update(crate::init_ui);
        let (window, view) = cx.update(|cx| {
            let options = gpui_kit::WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: Default::default(),
                    size: size(px(width), px(height)),
                })),
                ..Default::default()
            };
            let (window, view) =
                gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| build(window, cx)))
                    .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        });
        let bench = Self { window, view };
        bench.frame(cx);
        bench
    }

    pub fn frame(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }

    pub fn wait(&self, cx: &mut TestAppContext, what: &str, done: impl Fn(&V) -> bool) {
        let start = Instant::now();
        loop {
            self.frame(cx);
            if cx.read_entity(&self.view, |v, _| done(v)) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "timed out: {what} (a dialog is open: {})",
                self.asks(cx)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn wait_has(&self, cx: &mut TestAppContext, what: &str, id: impl Into<ElementId>) {
        let id = id.into();
        let start = Instant::now();
        loop {
            self.frame(cx);
            if self.has(cx, id.clone()) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "timed out: {what} (a dialog is open: {})",
                self.asks(cx)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        self.frame(cx);
    }

    pub fn press(&self, cx: &mut TestAppContext, key: &str) {
        cx.update_window(self.window.into(), |_, window, cx| window.press(key, cx))
            .unwrap();
        self.frame(cx);
    }

    pub fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        cx.update_window(self.window.into(), |_, window, cx| window.input(text, cx))
            .unwrap();
        self.frame(cx);
    }

    pub fn has(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    }

    pub fn asks(&self, cx: &mut TestAppContext) -> bool {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.has_active_dialog(cx)
        })
        .unwrap()
    }
}
