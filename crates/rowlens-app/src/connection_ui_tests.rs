//! The connection form in a test window, driven by clicks and keys.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::MutexGuard;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, Pixels, Size, Subscription, TestAppContext, WindowHandle,
    px, size,
};
use rowlens_core::{ConnectionConfig, Value};

use super::{ConnectionManager, ManagerEvent};
use crate::connections::{Connections, Source};

struct Bench {
    window: WindowHandle<Root>,
    form: Entity<ConnectionManager>,
    /// The connections the form asked to open.
    asked: Rc<RefCell<Vec<ConnectionConfig>>>,
    dir: tempfile::TempDir,
    _events: Subscription,
    /// Saving a connection writes to the shared config directory.
    _serial: MutexGuard<'static, ()>,
}

fn open(cx: &mut TestAppContext) -> Bench {
    open_sized(cx, size(px(900.), px(800.)))
}

fn open_sized(cx: &mut TestAppContext, size: Size<Pixels>) -> Bench {
    let serial = crate::test_support::serial();
    crate::test_support::isolate_config_dir();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let log = asked.clone();
    let (window, form, events) = cx.update(|cx| {
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                origin: Default::default(),
                size,
            })),
            ..Default::default()
        };
        let (window, form) = gpui_kit::open_window(options, cx, |window, cx| {
            let connections = cx.new(|_| Connections::load());
            cx.new(|cx| ConnectionManager::new(connections, window, cx))
        })
        .expect("window");
        let events = cx.subscribe(&form, move |_, event: &ManagerEvent, _| {
            if let ManagerEvent::Connect(config) = event {
                log.borrow_mut().push(config.clone());
            }
        });
        (window.downcast::<Root>().expect("root"), form, events)
    });
    let bench = Bench {
        window,
        form,
        asked,
        dir: tempfile::tempdir().unwrap(),
        _events: events,
        _serial: serial,
    };
    bench.frame(cx);
    bench
}

impl Bench {
    fn frame(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        self.frame(cx);
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        cx.update_window(self.window.into(), |_, window, cx| window.input(text, cx))
            .unwrap();
        self.frame(cx);
    }

    /// Pick a type in the dropdown, by its name.
    fn choose_type(&self, cx: &mut TestAppContext, name: &str) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.within("connection-type").click("input", cx)
        })
        .unwrap();
        self.frame(cx);
        self.type_text(cx, name);
        cx.update_window(self.window.into(), |_, window, cx| {
            window.press("enter", cx)
        })
        .unwrap();
        self.frame(cx);
    }

    fn has_browse(&self, cx: &mut TestAppContext) -> bool {
        cx.update_window(self.window.into(), |_, window, _| {
            window.try_find("browse-database").is_some()
        })
        .unwrap()
    }

    fn browse_is_locked(&self, cx: &mut TestAppContext) -> bool {
        cx.update_window(self.window.into(), |_, window, _| {
            window.find("browse-database").disabled() == Some(true)
        })
        .unwrap()
    }

    fn file(&self, cx: &mut TestAppContext) -> String {
        cx.read_entity(&self.form, |f, cx| f.database.read(cx).value().to_string())
    }

    fn url(&self, cx: &mut TestAppContext) -> (String, String) {
        cx.update_window(self.window.into(), |_, window, _| {
            let url = window.find("connection-url");
            (
                url.placeholder().unwrap_or_default().to_string(),
                url.value().unwrap_or_default().to_string(),
            )
        })
        .unwrap()
    }

    /// A database with one table `made_here`.
    fn database(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        let config = sqlite(&path);
        sql(config, "CREATE TABLE made_here (id INTEGER)");
        path
    }
}

fn sqlite(path: &Path) -> ConnectionConfig {
    let mut config = ConnectionConfig::new(rowlens_core::DriverKind::Sqlite);
    config.database = Some(path.to_string_lossy().into_owned());
    config
}

fn sql(config: ConnectionConfig, sql: &str) -> Vec<Vec<Value>> {
    let conn = futures::executor::block_on(Source::establish(config, false))
        .expect("connect")
        .conn;
    let sql = sql.to_owned();
    futures::executor::block_on(crate::runtime::run(async move {
        crate::edit::collect(&*conn, &sql)
            .await
            .map(|(rows, _)| rows)
    }))
    .expect("sql")
}

/// CONN-01: an existing SQLite file is connected without typing.
#[gpui_kit::test]
fn a_picked_sqlite_file_connects(cx: &mut TestAppContext) {
    let b = open(cx);
    let path = b.database("my shop 100%.db");
    b.choose_type(cx, "SQLite");
    b.click(cx, "browse-database");
    let picked = path.clone();
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        Some(vec![picked])
    });
    b.frame(cx);
    assert_eq!(b.file(cx), path.to_string_lossy(), "the whole path");

    b.click(cx, "connect");
    for _ in 0..200 {
        if !b.asked.borrow().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        b.frame(cx);
    }
    let config = b.asked.borrow().first().cloned().expect("a connection");
    assert_eq!(config.database.as_deref(), path.to_str());
    // It is the picked database, not a new empty one.
    assert!(sql(config, "SELECT id FROM made_here").is_empty());
}

#[gpui_kit::test]
fn the_url_example_follows_the_type(cx: &mut TestAppContext) {
    let b = open(cx);
    assert!(b.url(cx).0.starts_with("postgres://"));
    b.choose_type(cx, "SQLite");
    assert!(b.url(cx).0.starts_with("sqlite://"), "{:?}", b.url(cx));
    b.choose_type(cx, "Redis");
    assert!(b.url(cx).0.starts_with("redis://"), "{:?}", b.url(cx));

    b.click(cx, "connection-url");
    b.type_text(cx, "mysql://typed");
    b.choose_type(cx, "MongoDB");
    let (example, typed) = b.url(cx);
    assert!(example.starts_with("mongodb://"), "{example}");
    assert_eq!(typed, "mysql://typed", "typed text stays");
}

/// The smallest window of the app is 800×500.
#[gpui_kit::test]
fn only_sqlite_has_a_browse_button(cx: &mut TestAppContext) {
    let b = open_sized(cx, size(px(800.), px(500.)));
    assert!(!b.has_browse(cx), "PostgreSQL has no file");
    b.choose_type(cx, "SQLite");
    assert!(b.has_browse(cx));
    let bounds = cx
        .update_window(b.window.into(), |_, window, _| {
            window.find("browse-database").bounds()
        })
        .unwrap();
    assert!(bounds.size.width > px(40.), "not squeezed: {bounds:?}");
    assert!(
        bounds.right() <= px(800.) && bounds.bottom() <= px(500.),
        "{bounds:?}"
    );
    b.choose_type(cx, "MySQL");
    assert!(!b.has_browse(cx));
}

#[gpui_kit::test]
fn a_cancelled_file_dialog_changes_nothing(cx: &mut TestAppContext) {
    let b = open(cx);
    b.choose_type(cx, "SQLite");
    b.click(cx, "connection-database");
    b.type_text(cx, "/data/typed.db");

    b.click(cx, "browse-database");
    assert!(b.browse_is_locked(cx), "one dialog at a time");
    b.click(cx, "browse-database");
    cx.simulate_path_prompt_response(|_| None);
    b.frame(cx);
    assert!(!cx.did_prompt_for_paths(), "the second click opened none");
    assert_eq!(b.file(cx), "/data/typed.db");

    // It can be opened again.
    assert!(!b.browse_is_locked(cx));
    b.click(cx, "browse-database");
    cx.simulate_path_prompt_response(|_| Some(vec!["/data/other.db".into()]));
    b.frame(cx);
    assert_eq!(b.file(cx), "/data/other.db");
}

/// `~/` is written by people, not understood by SQLite.
#[gpui_kit::test]
fn a_typed_home_path_is_the_home_folder(cx: &mut TestAppContext) {
    let b = open(cx);
    b.choose_type(cx, "SQLite");
    b.click(cx, "connection-database");
    b.type_text(cx, "~/not made yet.db");
    b.click(cx, "connect");
    for _ in 0..200 {
        if !b.asked.borrow().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        b.frame(cx);
    }
    let config = b.asked.borrow().first().cloned().expect("a connection");
    let home = dirs::home_dir().unwrap().join("not made yet.db");
    assert_eq!(config.database.as_deref(), home.to_str());
}
