//! Helpers shared by the UI tests.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::{Root, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, ElementId, Entity, Render, TestAppContext, Window, WindowHandle, px,
    size,
};
use rowlens_core::{Connection, ConnectionConfig};

use crate::connections::Source;
use crate::databases::Databases;
use crate::tools::ToolContext;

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

/// A tool tab in a test window, on a SQLite file of its own.
pub struct ToolBench<V> {
    pub window: WindowHandle<Root>,
    pub view: Entity<V>,
    pub dir: tempfile::TempDir,
    /// Another session, to see what is really in the database.
    conn: Arc<dyn Connection>,
}

impl<V: Render> ToolBench<V> {
    /// Run `sql`, then open the view that `build` makes. `setup` changes the
    /// connection the view uses, named `bench` (Production, read-only).
    pub fn open(
        cx: &mut TestAppContext,
        sql: &[&str],
        setup: impl FnOnce(&mut ConnectionConfig),
        build: impl FnOnce(ToolContext, &mut Window, &mut Context<V>) -> V,
    ) -> Self {
        isolate_config_dir();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", dir.path().join("t.db").display());
        let mut config = ConnectionConfig::from_url(&url).unwrap();
        let establish = |config| {
            futures::executor::block_on(Source::establish(config, false)).expect("connect")
        };
        let conn = establish(config.clone()).conn;
        for sql in sql {
            query(&conn, sql);
        }
        config.name = "bench".into();
        setup(&mut config);
        let est = establish(config);
        let (window, view) = cx.update(|cx| {
            let options = gpui_kit::WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: Default::default(),
                    size: size(px(1100.), px(700.)),
                })),
                ..Default::default()
            };
            let (window, view) = gpui_kit::open_window(options, cx, |window, cx| {
                let ctx = ToolContext {
                    source: est.source,
                    databases: cx.new(Databases::new),
                };
                cx.new(|cx| build(ctx, window, cx))
            })
            .expect("window");
            (window.downcast::<Root>().expect("root"), view)
        });
        let bench = Self {
            window,
            view,
            dir,
            conn,
        };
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

    /// Database work finishes on other threads.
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

    /// A dialog is open.
    pub fn asks(&self, cx: &mut TestAppContext) -> bool {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.has_active_dialog(cx)
        })
        .unwrap()
    }

    /// The first cell of `sql`, as another session sees it.
    pub fn value(&self, sql: &str) -> String {
        query(&self.conn, sql)[0][0].display().into_owned()
    }
}

fn query(conn: &Arc<dyn Connection>, sql: &str) -> Vec<rowlens_core::Row> {
    let (conn, sql) = (conn.clone(), sql.to_owned());
    futures::executor::block_on(crate::runtime::run(async move {
        crate::data_tools::query(&*conn, &sql).await
    }))
    .expect("sql")
}
