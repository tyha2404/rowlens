//! A console tab in a test window, on real (SQLite) data.
//!
//! The ids in the comments (`SAFE-03`) are requirements of SPEC.md;
//! docs/test-coverage.md lists the tests of each one.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::{Root, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, ParentElement as _, TestAppContext, WindowHandle, px, size,
};
use rowlens_core::{Connection, ConnectionConfig, Environment, Value};

use crate::connections::Source;
use crate::console::ConsoleTab;
use crate::databases::Databases;
use crate::history::QueryHistory;

struct Bench {
    window: WindowHandle<Root>,
    console: Entity<ConsoleTab>,
    history: Entity<QueryHistory>,
    /// Another session, to see what is really in the database.
    conn: Arc<dyn Connection>,
    _dir: tempfile::TempDir,
}

fn sql(conn: &Arc<dyn Connection>, sql: &str) -> Vec<Vec<Value>> {
    let (conn, sql) = (conn.clone(), sql.to_owned());
    futures::executor::block_on(crate::runtime::run(async move {
        crate::edit::collect(&*conn, &sql)
            .await
            .map(|(rows, _)| rows)
    }))
    .expect("sql")
}

fn open(cx: &mut TestAppContext) -> Bench {
    open_with(cx, |_| {})
}

/// `setup` changes the connection the console uses (Production, read-only).
fn open_with(cx: &mut TestAppContext, setup: impl FnOnce(&mut ConnectionConfig)) -> Bench {
    crate::test_support::isolate_config_dir();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("c.db").display());
    let mut config = ConnectionConfig::from_url(&url).unwrap();
    let est =
        futures::executor::block_on(Source::establish(config.clone(), false)).expect("connect");
    sql(
        &est.conn,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT)",
    );
    sql(
        &est.conn,
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1234) \
         INSERT INTO t SELECT i, 'n' || i FROM n",
    );
    let conn = est.conn;
    config.name = "bench".into();
    setup(&mut config);
    let est = futures::executor::block_on(Source::establish(config, false)).expect("connect");
    let (source, session) = (est.source, est.conn);
    let history = cx.update(|cx| cx.new(QueryHistory::load));
    let log = history.clone();
    let (window, console) = cx.update(|cx| {
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                origin: Default::default(),
                size: size(px(1200.), px(800.)),
            })),
            ..Default::default()
        };
        let (window, view) = gpui_kit::open_window(options, cx, |window, cx| {
            let databases = cx.new(Databases::new);
            databases.update(cx, |d, cx| {
                d.set_source(Some((source.clone(), session)), cx)
            });
            cx.new(|cx| {
                let mut c = ConsoleTab::new("test", "", None, databases, log, window, cx);
                c.set_source(Some(source), cx);
                c
            })
        })
        .expect("window");
        (window.downcast::<Root>().expect("root"), view)
    });
    Bench {
        window,
        console,
        history,
        conn,
        _dir: dir,
    }
}

impl Bench {
    fn frame(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }

    fn wait(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        done: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        let start = Instant::now();
        loop {
            self.frame(cx);
            if done(self, cx) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "timed out: {what}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn shows(&self, cx: &mut TestAppContext, id: &'static str) -> bool {
        cx.update_window(self.window.into(), |_, window, _| {
            window.try_find((id, 0usize)).is_some()
        })
        .unwrap()
    }

    fn asks(&self, cx: &mut TestAppContext) -> bool {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.has_active_dialog(cx)
        })
        .unwrap()
    }

    fn run_sql(&self, cx: &mut TestAppContext, sql: &str) {
        let (console, sql) = (self.console.clone(), sql.to_owned());
        cx.update_window(self.window.into(), |_, window, cx| {
            console.update(cx, |c, cx| c.run_sql(sql, window, cx))
        })
        .unwrap();
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        self.frame(cx);
    }

    /// Cancel the open question (the toolbar has a Cancel button too).
    fn dismiss(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.within("dialog").click("cancel", cx)
        })
        .unwrap();
        self.frame(cx);
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        cx.update_window(self.window.into(), |_, window, cx| window.press(key, cx))
            .unwrap();
        self.frame(cx);
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        cx.update_window(self.window.into(), |_, window, cx| window.input(text, cx))
            .unwrap();
        self.frame(cx);
    }

    fn has(&self, cx: &mut TestAppContext, id: &'static str) -> bool {
        cx.update_window(self.window.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    }

    /// Run SQL that needs no question, to its end.
    fn run_to_end(&self, cx: &mut TestAppContext, sql: &str) {
        self.run_sql(cx, sql);
        self.settle(cx);
    }

    /// Wait until nothing runs (a question may be open).
    fn settle(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the end of the run", |b, cx| {
            cx.read_entity(&b.console, |c, _| !c.is_running())
        });
    }

    fn in_transaction(&self, cx: &mut TestAppContext) -> bool {
        cx.read_entity(&self.console, |c, _| c.in_transaction())
    }

    fn pending(&self, cx: &mut TestAppContext) -> usize {
        cx.read_entity(&self.console, |c, cx| c.pending_edits(cx))
    }

    /// Show the first rows of `t` in an editable grid.
    fn editable_rows(&self, cx: &mut TestAppContext) {
        self.run_to_end(cx, "SELECT id, name FROM t ORDER BY id LIMIT 5");
        self.wait(cx, "an editable grid", |b, cx| b.has(cx, "add-row"));
    }

    /// Double-click the name in the first row and replace it.
    fn edit_first_name(&self, cx: &mut TestAppContext, name: &str) {
        // Row 0, column 1: the table packs both into one id.
        cx.update_window(self.window.into(), |_, window, cx| {
            window.double_click(("table-cell", 1u64), cx)
        })
        .unwrap();
        self.frame(cx);
        // The test window has no frame clock to focus the box by itself.
        self.click(cx, ("table-cell", 1u64));
        self.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
        );
        self.type_text(cx, name);
        self.press(cx, "enter");
        assert_eq!(self.pending(cx), 1, "the edit is staged");
    }

    /// The name of row `id`, as another session sees it.
    fn name(&self, id: i64) -> String {
        sql(&self.conn, &format!("SELECT name FROM t WHERE id = {id}"))[0][0]
            .display()
            .into_owned()
    }

    /// Create a schema through the console, which then reloads its metadata.
    fn create(&self, cx: &mut TestAppContext, ddl: &[&str]) {
        for statement in ddl {
            self.run_to_end(cx, statement);
        }
        let tables = 1 + ddl.iter().filter(|s| s.starts_with("CREATE")).count();
        self.wait(cx, "the new tables", |b, cx| {
            cx.read_entity(&b.console, |c, cx| c.known_tables(cx) == tables)
        });
    }

    /// Type into the editor: `text` at once, then `last` as the key press
    /// that opens the suggestions.
    fn type_sql(&self, cx: &mut TestAppContext, text: &str, last: &str) {
        let console = self.console.clone();
        cx.update_window(self.window.into(), |_, window, cx| {
            console.update(cx, |c, cx| c.focus_editor(window, cx))
        })
        .unwrap();
        self.frame(cx);
        self.type_text(cx, text);
        if !last.is_empty() {
            self.type_text(cx, last);
        }
    }

    fn suggestions(&self, cx: &mut TestAppContext) -> Vec<(String, String)> {
        cx.read_entity(&self.console, |c, cx| c.suggestions(cx))
    }

    fn text(&self, cx: &mut TestAppContext) -> String {
        cx.read_entity(&self.console, |c, cx| c.text(cx))
    }

    /// Rows of `query`, as another session sees them.
    fn values(&self, query: &str) -> Vec<Vec<String>> {
        let rows = sql(&self.conn, query);
        rows.iter()
            .map(|r| r.iter().map(|v| v.display().into_owned()).collect())
            .collect()
    }

    fn logged_changes(&self, cx: &mut TestAppContext) -> usize {
        cx.read_entity(&self.history, |h, _| h.changes().len())
    }

    fn rows(&self) -> i64 {
        match sql(&self.conn, "SELECT COUNT(*) FROM t")[0][0] {
            Value::Int(n) => n,
            ref v => panic!("{v:?}"),
        }
    }
}

/// "Insert & Run" of the history asks like the editor does.
#[gpui_kit::test]
fn sql_from_elsewhere_is_confirmed_too(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.run_sql(cx, "SELECT * FROM t LIMIT 3");
    bench.wait(cx, "rows", |b, cx| {
        cx.read_entity(&b.console, |c, cx| c.has_results(cx) && !c.is_running())
    });
    assert!(!bench.asks(cx));

    bench.run_sql(cx, "DELETE FROM t");
    bench.frame(cx);
    assert!(bench.asks(cx), "a DELETE without WHERE must ask first");
    assert_eq!(bench.rows(), 1234);

    // Going on runs it.
    cx.update_window(bench.window.into(), |_, window, cx| {
        window.press("enter", cx)
    })
    .unwrap();
    bench.wait(cx, "the DELETE", |b, _| b.rows() == 0);
}

/// `auto_count_rows` is off by default: a table opens without COUNT(*), and
/// the button counts.
#[gpui_kit::test]
fn rows_are_counted_when_asked(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    let console = bench.console.clone();
    cx.update_window(bench.window.into(), |_, window, cx| {
        console.update(cx, |c, cx| {
            c.set_table_view("main", "t", "", "", window, cx);
            c.refresh_table(window, cx);
        })
    })
    .unwrap();
    bench.wait(cx, "the first page", |b, cx| b.shows(cx, "count-rows"));
    // It stays uncounted on the next page too.
    cx.update_window(bench.window.into(), |_, window, cx| {
        window.click(("next-page", 0usize), cx)
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    bench.wait(cx, "the second page", |b, cx| b.shows(cx, "count-rows"));
    cx.update_window(bench.window.into(), |_, window, cx| {
        window.click(("count-rows", 0usize), cx)
    })
    .unwrap();
    bench.wait(cx, "the count", |b, cx| {
        b.shows(cx, "next-page") && !b.shows(cx, "count-rows")
    });
}

fn production(config: &mut ConnectionConfig) {
    config.environment = Environment::Production;
}

/// SAFE-03, CON-10, CON-12: a write on Production asks, then waits in a
/// transaction for Commit.
#[gpui_kit::test]
fn a_production_write_is_confirmed_and_waits_for_commit(cx: &mut TestAppContext) {
    let bench = open_with(cx, production);
    bench.frame(cx);
    let update = "UPDATE t SET name = 'x' WHERE id = 1";

    bench.run_sql(cx, update);
    bench.wait(cx, "the question", |b, cx| b.asks(cx));
    bench.dismiss(cx);
    bench.settle(cx);
    assert!(!bench.in_transaction(cx), "Cancel runs nothing");

    bench.run_sql(cx, update);
    bench.wait(cx, "the question", |b, cx| b.asks(cx));
    bench.click(cx, "ok");
    bench.wait(cx, "the UPDATE", |b, cx| b.in_transaction(cx));
    bench.settle(cx);
    assert_eq!(bench.name(1), "n1", "not committed yet");

    bench.click(cx, "commit");
    bench.wait(cx, "the COMMIT", |b, cx| !b.in_transaction(cx));
    assert_eq!(bench.name(1), "x");
}

/// SAFE-03: a dangerous write on Production needs the connection's name.
#[gpui_kit::test]
fn a_dangerous_production_write_needs_the_name_typed(cx: &mut TestAppContext) {
    let bench = open_with(cx, production);
    bench.frame(cx);
    bench.run_sql(cx, "DELETE FROM t");
    bench.wait(cx, "the question", |b, cx| b.has(cx, "typed-ok"));
    bench.press(cx, "enter");
    bench.type_text(cx, "benc");
    bench.press(cx, "enter");
    bench.settle(cx);
    assert!(bench.asks(cx), "a wrong name keeps the question open");
    assert!(!bench.in_transaction(cx), "and runs nothing");

    bench.type_text(cx, "h");
    bench.press(cx, "enter");
    bench.wait(cx, "the DELETE", |b, cx| b.in_transaction(cx));
    bench.settle(cx);
    bench.click(cx, "rollback");
    bench.wait(cx, "the ROLLBACK", |b, cx| !b.in_transaction(cx));
    assert_eq!(bench.rows(), 1234);
}

/// SAFE-05, GRID-10: a read-only connection refuses SQL and grid edits.
#[gpui_kit::test]
fn a_read_only_connection_changes_nothing(cx: &mut TestAppContext) {
    let bench = open_with(cx, |c| c.read_only = true);
    bench.frame(cx);
    bench.run_to_end(cx, "UPDATE t SET name = 'x' WHERE id = 1");
    assert!(!bench.asks(cx));
    assert_eq!(bench.name(1), "n1");

    bench.run_to_end(cx, "SELECT id, name FROM t ORDER BY id LIMIT 5");
    bench.wait(cx, "the rows", |b, cx| {
        cx.update_window(b.window.into(), |_, window, _| {
            window.try_find(("table-cell", 1u64)).is_some()
        })
        .unwrap()
    });
    cx.update_window(bench.window.into(), |_, window, cx| {
        window.double_click(("table-cell", 1u64), cx)
    })
    .unwrap();
    bench.type_text(cx, "x");
    bench.press(cx, "enter");
    assert_eq!(bench.pending(cx), 0);
    assert!(!bench.has(cx, "add-row"), "no edit buttons");
}

/// CON-11: in Tx: Manual a read opens no transaction, the first write does.
/// CON-10: the mode is locked while it is open.
#[gpui_kit::test]
fn a_manual_transaction_starts_at_the_first_write(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.click(cx, "tx-mode");
    bench.run_to_end(cx, "SELECT * FROM t LIMIT 3");
    assert!(!bench.in_transaction(cx));
    bench.run_to_end(cx, "UPDATE t SET name = 'x' WHERE id = 1");
    assert!(bench.in_transaction(cx));
    assert_eq!(bench.name(1), "n1");

    bench.click(cx, "tx-mode");
    bench.run_to_end(cx, "UPDATE t SET name = 'y' WHERE id = 2");
    assert!(bench.in_transaction(cx), "still the same transaction");
    bench.click(cx, "rollback");
    bench.wait(cx, "the ROLLBACK", |b, cx| !b.in_transaction(cx));
    assert_eq!((bench.name(1), bench.name(2)), ("n1".into(), "n2".into()));
}

/// SAFE-06: console changes reach the change log on COMMIT only.
#[gpui_kit::test]
fn the_change_log_follows_the_transaction(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    let before = bench.logged_changes(cx);
    bench.click(cx, "tx-mode");
    for (button, logged) in [("rollback", 0), ("commit", 1)] {
        bench.run_to_end(cx, "UPDATE t SET name = 'x' WHERE id = 1");
        assert_eq!(bench.logged_changes(cx), before, "nothing before the end");
        bench.click(cx, button);
        bench.wait(cx, button, |b, cx| !b.in_transaction(cx));
        assert_eq!(bench.logged_changes(cx), before + logged, "{button}");
    }
    let undo = cx.read_entity(&bench.history, |h, _| {
        h.changes()
            .iter()
            .filter_map(|e| e.change.as_ref()?.undo.clone())
            .collect::<Vec<_>>()
    });
    assert!(undo.iter().any(|u| u.contains("'n1'")), "{undo:?}");
}

/// GRID-11, GRID-13, GRID-14: edit a cell, look at the SQL, submit it.
#[gpui_kit::test]
fn a_cell_is_edited_previewed_and_saved(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.editable_rows(cx);
    let logged = bench.logged_changes(cx);
    bench.edit_first_name(cx, "it's new");
    assert_eq!(bench.name(1), "n1", "staged, not saved");

    bench.click(cx, "preview-edits");
    assert!(bench.asks(cx), "the SQL is shown");
    assert_eq!(bench.name(1), "n1", "looking saves nothing");
    bench.click(cx, "submit-preview");
    bench.wait(cx, "the save", |b, cx| b.pending(cx) == 0);
    assert_eq!(bench.name(1), "it's new");
    assert_eq!(bench.logged_changes(cx), logged + 1, "SAFE-06");
}

/// GRID-15: a row somebody else changed is not overwritten, and the staged
/// edit stays.
#[gpui_kit::test]
fn a_row_changed_by_someone_else_is_a_conflict(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.editable_rows(cx);
    bench.edit_first_name(cx, "mine");
    sql(&bench.conn, "UPDATE t SET name = 'theirs' WHERE id = 1");
    bench.click(cx, "submit-edits");
    bench.settle(cx);
    assert_eq!(bench.name(1), "theirs");
    assert_eq!(bench.pending(cx), 1);
}

/// GRID-14: saved inside the open transaction, an edit is undone with it.
#[gpui_kit::test]
fn a_grid_save_joins_the_open_transaction(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.click(cx, "tx-mode");
    bench.run_to_end(cx, "UPDATE t SET name = 'two' WHERE id = 2");
    bench.editable_rows(cx);
    bench.edit_first_name(cx, "one");
    bench.click(cx, "submit-edits");
    bench.wait(cx, "the save", |b, cx| b.pending(cx) == 0);
    assert!(bench.in_transaction(cx), "saving does not end it");
    assert_eq!(bench.name(1), "n1");
    bench.click(cx, "rollback");
    bench.wait(cx, "the ROLLBACK", |b, cx| !b.in_transaction(cx));
    assert_eq!((bench.name(1), bench.name(2)), ("n1".into(), "n2".into()));
}

/// SAFE-03: saving the grid on Production asks; Cancel keeps the edit.
#[gpui_kit::test]
fn a_grid_save_on_production_is_confirmed(cx: &mut TestAppContext) {
    let bench = open_with(cx, production);
    bench.frame(cx);
    bench.editable_rows(cx);
    bench.edit_first_name(cx, "new");
    bench.click(cx, "submit-edits");
    assert!(bench.asks(cx));
    bench.dismiss(cx);
    bench.settle(cx);
    assert_eq!((bench.name(1), bench.pending(cx)), ("n1".into(), 1));

    bench.click(cx, "submit-edits");
    bench.click(cx, "ok");
    bench.wait(cx, "the save", |b, cx| b.pending(cx) == 0);
    assert_eq!(bench.name(1), "new");
}

/// SAFE-03: the question before a save shows the whole statement; a long one
/// scrolls, and the buttons stay on screen.
#[gpui_kit::test]
fn a_grid_save_question_shows_the_whole_statement(cx: &mut TestAppContext) {
    let bench = open_with(cx, production);
    bench.frame(cx);
    bench.editable_rows(cx);
    bench.edit_first_name(cx, &"long value ".repeat(100));
    bench.click(cx, "submit-edits");
    bench.wait(cx, "the question", |b, cx| b.has(cx, "typed-sql"));
    let (sql, ok) = cx
        .update_window(bench.window.into(), |_, window, _| {
            (
                window.find("typed-sql").bounds(),
                window.find("ok").bounds(),
            )
        })
        .unwrap();
    assert!(sql.size.height >= px(120.), "cut short: {sql:?}");
    assert!(
        sql.bottom() <= ok.top() && ok.bottom() <= px(800.),
        "{ok:?}"
    );
}

/// GRID-16: staged edits survive: no new page, and a new run asks first.
#[gpui_kit::test]
fn staged_edits_are_not_lost_to_a_page_or_a_run(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    let console = bench.console.clone();
    cx.update_window(bench.window.into(), |_, window, cx| {
        console.update(cx, |c, cx| {
            c.set_table_view("main", "t", "", "", window, cx);
            c.refresh_table(window, cx);
        })
    })
    .unwrap();
    bench.wait(cx, "an editable grid", |b, cx| b.has(cx, "add-row"));
    bench.edit_first_name(cx, "new");
    bench.click(cx, ("next-page", 0usize));
    bench.settle(cx);
    assert_eq!(bench.pending(cx), 1);
    assert!(!bench.asks(cx));

    bench.run_sql(cx, "SELECT 1");
    bench.frame(cx);
    assert!(bench.asks(cx), "a run would replace the rows");
    bench.dismiss(cx);
    bench.settle(cx);
    assert_eq!(bench.pending(cx), 1);
}

const SHOP: &[&str] = &[
    "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT)",
    "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers (id))",
    "CREATE TABLE cats (id INTEGER PRIMARY KEY)",
    "INSERT INTO customers VALUES (1, 'An'), (2, 'Binh')",
    "INSERT INTO orders VALUES (10, 2), (11, NULL)",
];

/// SQL-01: a related table is picked after JOIN, and the statement runs.
#[gpui_kit::test]
fn a_related_table_is_joined_from_the_suggestions(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.create(cx, SHOP);

    let start = "CREATE TABLE joined AS SELECT o.id AS oid, c.name FROM orders o JOIN ";
    bench.type_sql(cx, start, "c");
    assert_eq!(
        bench.suggestions(cx).first(),
        Some(&("customers".into(), "ON c.id = o.customer_id".into()))
    );
    bench.press(cx, "enter");
    assert_eq!(
        bench.text(cx),
        format!("{start}customers c ON c.id = o.customer_id")
    );
    bench.click(cx, "run");
    bench.settle(cx);
    assert_eq!(bench.values("SELECT * FROM joined"), [["10", "Binh"]]);
}

/// SQL-01: with "suggest while typing" off, the shortcut still offers joins.
#[gpui_kit::test]
fn joins_are_suggested_on_request_when_auto_is_off(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.create(cx, SHOP);
    cx.update(|cx| {
        let mut settings = crate::settings::settings(cx).clone();
        settings.editor.auto_complete = false;
        cx.set_global(crate::settings::AppSettings(settings));
        cx.bind_keys([gpui_kit::KeyBinding::new(
            "alt-space",
            gpui_kit::component::input::ShowCompletions,
            Some("Input && mode == editor"),
        )]);
    });

    bench.type_sql(cx, "SELECT * FROM orders o JOIN ", "c");
    assert!(bench.suggestions(cx).is_empty(), "typing opens nothing");
    bench.press(cx, "alt-space");
    assert_eq!(
        bench.suggestions(cx).first(),
        Some(&("customers".into(), "ON c.id = o.customer_id".into()))
    );
}

/// SQL-01: the whole condition is picked after ON, and the statement runs.
#[gpui_kit::test]
fn a_join_condition_is_completed_after_on(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.create(cx, SHOP);

    let start = "CREATE TABLE joined AS SELECT o.id AS oid, c.name \
                 FROM orders o JOIN customers c ON ";
    bench.type_sql(cx, start, "c");
    assert_eq!(
        bench.suggestions(cx).first(),
        Some(&("c.id = o.customer_id".into(), "foreign key".into()))
    );
    bench.press(cx, "enter");
    assert_eq!(bench.text(cx), format!("{start}c.id = o.customer_id"));
    bench.click(cx, "run");
    bench.settle(cx);
    assert_eq!(bench.values("SELECT * FROM joined"), [["10", "Binh"]]);
}

/// SQL-01: near the right edge of a small window the list moves left instead
/// of being cut, so conditions that differ at their end stay readable.
#[gpui_kit::test]
fn suggestions_keep_their_width_near_the_window_edge(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.create(cx, SHOP);
    let list = |cx: &mut TestAppContext| {
        bench.frame(cx);
        cx.update_window(bench.window.into(), |_, window, _| {
            window.find("completion-menu").bounds()
        })
        .unwrap()
    };

    let start = "CREATE TABLE joined AS SELECT o.id AS oid, c.name \
                 FROM orders o JOIN customers c ON ";
    bench.type_sql(cx, start, "c");
    let roomy = list(cx);
    cx.simulate_window_resize(bench.window.into(), size(px(800.), px(500.)));
    let small = list(cx);
    assert!(roomy.right() > px(800.), "it would not fit: {roomy:?}");
    assert_eq!(small.size.width, roomy.size.width);
    assert!(small.right() <= px(800.), "{small:?}");
}

/// SQL-01: two keys lead to the same table; the second one is picked while
/// the table is in the statement already.
#[gpui_kit::test]
fn a_second_key_to_the_same_table_is_joined(cx: &mut TestAppContext) {
    let bench = open(cx);
    bench.frame(cx);
    bench.create(
        cx,
        &[
            "CREATE TABLE addresses (id INTEGER PRIMARY KEY, city TEXT)",
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, \
             bill_id INTEGER REFERENCES addresses (id), ship_id INTEGER REFERENCES addresses (id))",
            "INSERT INTO addresses VALUES (1, 'Hue'), (2, 'Hanoi')",
            "INSERT INTO orders VALUES (10, 1, 2)",
        ],
    );

    let start = "CREATE TABLE joined AS SELECT a.city AS bill, a2.city AS ship \
                 FROM orders o JOIN addresses a ON a.id = o.bill_id JOIN ";
    bench.type_sql(cx, start, "a");
    let offered = bench.suggestions(cx);
    let ship = ("addresses".to_owned(), "ON a2.id = o.ship_id".to_owned());
    let bill = ("addresses".to_owned(), "ON a2.id = o.bill_id".to_owned());
    assert!(
        offered[..2].contains(&ship) && offered[..2].contains(&bill),
        "{offered:?}"
    );
    if offered[1] == ship {
        bench.press(cx, "down");
    }
    bench.press(cx, "enter");
    assert_eq!(
        bench.text(cx),
        format!("{start}addresses a2 ON a2.id = o.ship_id")
    );
    bench.click(cx, "run");
    bench.settle(cx);
    assert_eq!(bench.values("SELECT * FROM joined"), [["Hue", "Hanoi"]]);
}

/// Open `main.t` as a data view, as a click in the Explorer does.
fn view_table(bench: &Bench, cx: &mut TestAppContext, load: bool) {
    let console = bench.console.clone();
    cx.update_window(bench.window.into(), |_, window, cx| {
        console.update(cx, |c, cx| {
            c.set_table_view("main", "t", "", "", window, cx);
            if load {
                c.refresh_table(window, cx);
            }
        })
    })
    .unwrap();
}

/// The toolbar of a table on Production stays on one row at the width the
/// default window (1280 px) leaves beside the Explorer (260 px).
#[gpui_kit::test]
fn the_table_toolbar_stays_on_one_row(cx: &mut TestAppContext) {
    let bench = open_with(cx, production);
    cx.simulate_window_resize(bench.window.into(), size(px(1020.), px(760.)));
    view_table(&bench, cx, true);
    bench.wait(cx, "the first page", |b, cx| b.shows(cx, "count-rows"));
    let (first, all) = cx
        .update_window(bench.window.into(), |_, window, _| {
            let first = window.find("refresh-table").bounds();
            let rest = ["tx-mode", "show-sql", "open-in-console", "view-more"];
            let all: Vec<_> = rest
                .into_iter()
                .filter_map(|id| Some((id, window.try_find(id)?.bounds())))
                .collect();
            (first, all)
        })
        .unwrap();
    assert!(all.len() >= 2, "{all:?}");
    for (id, bounds) in all {
        assert_eq!(bounds.top(), first.top(), "{id} is on another row");
    }
}

/// A restored table whose connection is not open yet says that it waits,
/// instead of showing the hint of the SQL editor.
#[gpui_kit::test]
fn a_table_without_its_connection_says_it_waits(cx: &mut TestAppContext) {
    let bench = open(cx);
    let console = bench.console.clone();
    cx.update(|cx| console.update(cx, |c, cx| c.set_source(None, cx)));
    view_table(&bench, cx, false);
    bench.frame(cx);
    assert!(bench.has(cx, "table-waiting"));
    assert!(!bench.has(cx, "output-log"));
}

/// SAFE-03: the question leads with the number of rows and shows the
/// statement once, in a block of its own.
#[gpui_kit::test]
fn a_destructive_question_leads_with_the_number(cx: &mut TestAppContext) {
    let bench = open_with(cx, production);
    bench.frame(cx);
    bench.run_sql(cx, "DELETE FROM t");
    bench.wait(cx, "the question", |b, cx| b.has(cx, "typed-ok"));
    assert!(bench.has(cx, "typed-headline"));
    assert!(bench.has(cx, "typed-sql"));
}

/// Choose `density` in the real Settings form, over the open console, and
/// save. `ui_font_size` is typed in when it is given.
fn save_density(b: &Bench, cx: &mut TestAppContext, density: &str, ui_font_size: Option<&str>) {
    cx.update_window(b.window.into(), |_, window, cx| {
        let panel = cx.new(|cx| crate::settings::SettingsPanel::new(window, cx));
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title("Settings").w(px(640.)).child(panel.clone())
        });
    })
    .unwrap();
    b.frame(cx);
    cx.update_window(b.window.into(), |_, window, cx| {
        window.within("grid-density").click("input", cx)
    })
    .unwrap();
    b.frame(cx);
    b.type_text(cx, density);
    b.press(cx, "enter");
    if let Some(size) = ui_font_size {
        b.click(cx, "ui-font-size");
        let all = if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        };
        b.press(cx, all);
        b.type_text(cx, size);
    }
    b.click(cx, "save-settings");
    // The file is written on another thread.
    b.wait(cx, "the saved settings", |_, _| {
        rowlens_config::Settings::default_path().is_file()
    });
    cx.update_window(b.window.into(), |_, window, cx| window.close_dialog(cx))
        .unwrap();
    b.frame(cx);
    assert!(!b.asks(cx));
}

/// The bounds of the name in the first row.
fn first_name_bounds(b: &Bench, cx: &mut TestAppContext) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    cx.update_window(b.window.into(), |_, window, _| {
        window.find(("table-cell", 1u64)).bounds()
    })
    .unwrap()
}

/// From the top of the first row to the top of the second.
fn row_height(b: &Bench, cx: &mut TestAppContext) -> gpui_kit::Pixels {
    let second = cx
        .update_window(b.window.into(), |_, window, _| {
            window.find(("table-cell", (1u64 << 32) | 1)).bounds()
        })
        .unwrap();
    second.top() - first_name_bounds(b, cx).top()
}

/// GRID-22: the density changes the rows of a grid that is open.
#[gpui_kit::test]
fn density_changes_an_open_grid(cx: &mut TestAppContext) {
    let _serial = crate::test_support::serial();
    let b = open(cx);
    std::fs::remove_file(rowlens_config::Settings::default_path()).ok();
    b.editable_rows(cx);
    b.edit_first_name(cx, "edited");
    b.click(cx, ("table-cell", 1u64));
    let selected =
        |cx: &mut TestAppContext| cx.read_entity(&b.console, |c, cx| c.selected_grid_cell(cx));
    let runs = |cx: &mut TestAppContext| cx.read_entity(&b.history, |h, _| h.entries().len());
    let (before, ran) = (selected(cx), runs(cx));
    assert!(before.is_some(), "a cell is selected");
    assert_eq!(row_height(&b, cx), px(32.));

    save_density(&b, cx, "Compact", None);
    assert_eq!(row_height(&b, cx), px(24.));
    assert_eq!(b.pending(cx), 1, "the staged edit is kept");
    assert_eq!(selected(cx), before, "so is the selection");
    assert_eq!(runs(cx), ran, "nothing ran again");

    save_density(&b, cx, "Comfortable", None);
    assert_eq!(row_height(&b, cx), px(32.));
}

/// GRID-22: a cell is edited inside its low row, whatever the font size.
#[gpui_kit::test]
fn a_compact_cell_is_edited(cx: &mut TestAppContext) {
    let _serial = crate::test_support::serial();
    let b = open(cx);
    std::fs::remove_file(rowlens_config::Settings::default_path()).ok();
    b.editable_rows(cx);
    for font_size in ["14", "20", "24"] {
        save_density(&b, cx, "Compact", Some(font_size));
        cx.update_window(b.window.into(), |_, window, cx| {
            window.double_click(("table-cell", 1u64), cx)
        })
        .unwrap();
        b.frame(cx);
        let cell = first_name_bounds(&b, cx);
        let input = cx
            .update_window(b.window.into(), |_, window, _| {
                window.find("cell-input").bounds()
            })
            .unwrap();
        assert!(
            input.top() >= cell.top() && input.bottom() <= cell.bottom(),
            "font {font_size}: {input:?} in {cell:?}"
        );
        b.press(cx, "escape");
    }
    b.edit_first_name(cx, "low row");
}
