use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};

use crate::app_info::APP_NAME;
use crate::test_support::AppBench;
use crate::workspace::Workspace;

#[gpui_kit::test]
async fn the_window_shows_the_app_name(cx: &mut TestAppContext) {
    let bench = AppBench::open(cx, Workspace::new);
    let label = cx
        .update_window(bench.window.into(), |_, window, _| {
            window
                .try_find("app-name")
                .and_then(|el| el.label().map(str::to_owned))
        })
        .unwrap();
    assert_eq!(label.as_deref(), Some(APP_NAME));
}

#[gpui_kit::test]
async fn tabs_follow_mouse_and_keys(cx: &mut TestAppContext) {
    let bench = AppBench::open(cx, Workspace::new);

    // Open 3 tabs with the '+' button and keyboard shortcut.
    bench.click(cx, "new-tab");
    bench.click(cx, "new-tab");
    bench.press(
        cx,
        if cfg!(target_os = "macos") {
            "cmd-t"
        } else {
            "ctrl-t"
        },
    );

    assert!(bench.has(cx, ("tab", 0usize)));
    assert!(bench.has(cx, ("tab", 1usize)));
    assert!(bench.has(cx, ("tab", 2usize)));

    // Switch to tab 0 by clicking it.
    bench.click(cx, ("tab", 0usize));
    let active = cx.read_entity(&bench.view, |w, _| w.active_tab_index());
    assert_eq!(active, Some(0));

    // Move tab 0 right with Ctrl+Shift+PageDown -> becomes index 1.
    let first_id = cx.read_entity(&bench.view, |w, _| w.tab_id(0));
    bench.press(cx, "ctrl-shift-pagedown");
    assert_eq!(
        cx.read_entity(&bench.view, |w, _| w.active_tab_index()),
        Some(1)
    );
    assert_eq!(cx.read_entity(&bench.view, |w, _| w.tab_id(1)), first_id);

    // Move tab 1 left with Ctrl+Shift+PageUp -> back to index 0.
    bench.press(cx, "ctrl-shift-pageup");
    assert_eq!(
        cx.read_entity(&bench.view, |w, _| w.active_tab_index()),
        Some(0)
    );
    assert_eq!(cx.read_entity(&bench.view, |w, _| w.tab_id(0)), first_id);

    // Drag tab 0 to tab 2 with mouse -> moves to index 2.
    cx.update_window(bench.window.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.drag_to(("tab", 0usize), ("tab", 2usize), cx);
    })
    .unwrap();
    bench.frame(cx);
    assert_eq!(cx.read_entity(&bench.view, |w, _| w.tab_id(2)), first_id);

    // Close active tab with Mod+W -> 2 tabs remain.
    bench.press(
        cx,
        if cfg!(target_os = "macos") {
            "cmd-w"
        } else {
            "ctrl-w"
        },
    );
    assert!(bench.has(cx, ("tab", 1usize)));
    assert!(!bench.has(cx, ("tab", 2usize)));

    // Close tab 0 with its close button -> 1 tab remains.
    bench.click(cx, ("close-tab", 0usize));
    assert!(bench.has(cx, ("tab", 0usize)));
    assert!(!bench.has(cx, ("tab", 1usize)));
}

#[gpui_kit::test]
async fn the_empty_window_shows_what_to_do(cx: &mut TestAppContext) {
    let bench = AppBench::open_sized(cx, 800., 500., Workspace::new);
    assert!(bench.has(cx, "app-name"));
    assert!(bench.has(cx, "empty-hint"));
    assert!(bench.has(cx, "empty-shortcut"));
    assert!(bench.has(cx, "status-bar"));

    // Open 20 long-named tabs at 800x500; every toolbar, tab-bar, and status-bar button
    // must still stay inside the window bounds.
    cx.update_entity(&bench.view, |w, cx| {
        for i in 1..=20 {
            w.open_named_tab(
                format!("Very Long Tab Title Number {i} With Lots Of Words To Overflow"),
                cx,
            );
        }
    });
    bench.frame(cx);

    cx.update_window(bench.window.into(), |_, window, _| {
        for id in [
            "new-tab",
            "toolbar-palette",
            "toolbar-settings",
            "app-version",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.right() <= gpui_kit::px(800.),
                "{id} overflows right edge: {:?}",
                bounds
            );
            assert!(
                bounds.bottom() <= gpui_kit::px(500.),
                "{id} overflows bottom edge: {:?}",
                bounds
            );
        }
    })
    .unwrap();
}

#[gpui_kit::test]
async fn unsaved_work_is_asked_about(cx: &mut TestAppContext) {
    let bench = AppBench::open(cx, Workspace::new);
    let mod_w = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };

    // Clean tab closes without asking.
    bench.click(cx, "new-tab");
    assert!(bench.has(cx, ("tab", 0usize)));
    bench.press(cx, mod_w);
    assert!(!bench.asks(cx));
    assert!(!bench.has(cx, ("tab", 0usize)));

    // Tab with unsaved work asks before closing.
    cx.update_entity(&bench.view, |w, cx| {
        w.open_unsaved_test_tab("Draft Note".into(), cx);
    });
    bench.frame(cx);
    assert!(bench.has(cx, ("tab", 0usize)));

    bench.press(cx, mod_w);
    assert!(
        bench.asks(cx),
        "expected confirm dialog when closing unsaved tab"
    );
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));
    assert!(bench.has(cx, ("tab", 0usize)));

    // Quit when unsaved work exists also asks.
    let mod_q = if cfg!(target_os = "macos") {
        "cmd-q"
    } else {
        "ctrl-q"
    };
    bench.press(cx, mod_q);
    assert!(
        bench.asks(cx),
        "expected confirm dialog when quitting with unsaved work"
    );
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));
    assert!(bench.has(cx, ("tab", 0usize)));

    // Discard closes the tab.
    bench.press(cx, mod_w);
    assert!(bench.asks(cx));
    bench.click(cx, "confirm-discard");
    assert!(!bench.asks(cx));
    assert!(!bench.has(cx, ("tab", 0usize)));
}

#[gpui_kit::test]
async fn focus_returns_after_closing_tab_from_input(cx: &mut TestAppContext) {
    let bench = AppBench::open(cx, Workspace::new);
    let mod_comma = if cfg!(target_os = "macos") {
        "cmd-,"
    } else {
        "ctrl-,"
    };
    let mod_w = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    let mod_t = if cfg!(target_os = "macos") {
        "cmd-t"
    } else {
        "ctrl-t"
    };

    // Open Settings, focus its font input, close with Mod+W -> Mod+T must still work.
    bench.press(cx, mod_comma);
    bench.click(cx, "settings-font-input");
    bench.press(cx, mod_w);
    assert!(!bench.has(cx, ("tab", 0usize)));
    bench.press(cx, mod_t);
    assert!(
        bench.has(cx, ("tab", 0usize)),
        "Mod+T failed after Mod+W from input"
    );

    // Open Settings as second tab, focus its font input, close via close-tab button -> Mod+T must work.
    bench.press(cx, mod_comma);
    bench.click(cx, "settings-font-input");
    bench.click(cx, ("close-tab", 1usize));
    assert!(!bench.has(cx, ("tab", 1usize)));
    bench.press(cx, mod_t);
    assert!(
        bench.has(cx, ("tab", 1usize)),
        "Mod+T failed after button close from input"
    );
}

#[gpui_kit::test]
async fn window_close_and_second_quit_respect_confirm_dialog(cx: &mut TestAppContext) {
    let _guard = crate::test_support::serial();
    let bench = AppBench::open(cx, Workspace::new);
    cx.update_entity(&bench.view, |w, cx| {
        w.open_unsaved_test_tab("Draft Note".into(), cx);
    });
    bench.frame(cx);

    // 1. Clicking window close button (on_window_should_close) asks before closing.
    let should_close = cx
        .update_window(bench.window.into(), |_, window, cx| {
            bench
                .view
                .update(cx, |w, cx| w.on_close_requested(window, cx))
        })
        .unwrap();
    bench.frame(cx);
    assert!(
        !should_close,
        "window should not close directly with unsaved work"
    );
    assert!(bench.asks(cx), "expected confirm dialog on window close");

    // 2. Pressing Mod+Q while the confirm dialog is open must not quit or open a second dialog.
    let mod_q = if cfg!(target_os = "macos") {
        "cmd-q"
    } else {
        "ctrl-q"
    };
    bench.press(cx, mod_q);
    assert!(bench.asks(cx));
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx), "only one dialog should have been open");
}

#[gpui_kit::test]
async fn the_window_menu_is_drawn(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;

    let bench = AppBench::open(cx, |window, cx| {
        Workspace::new_with_menu_bar(window, cx, true)
    });
    assert!(
        bench.has(cx, "app-menu-bar"),
        "in-window menu bar must be drawn"
    );
    cx.update_window(bench.window.into(), |_, window, _| {
        let bounds = window.find("app-menu-bar").bounds();
        assert!(
            bounds.size.width > gpui_kit::px(0.) && bounds.size.height > gpui_kit::px(0.),
            "menu bar must have non-zero size, got {bounds:?}"
        );
    })
    .unwrap();

    // Click the File menu button -> popup menu opens and its first item is New Tab.
    let file_ix = if cfg!(target_os = "macos") {
        1usize
    } else {
        0usize
    };
    cx.update_window(bench.window.into(), |_, window, cx| {
        window.within(file_ix).click("menu", cx);
    })
    .unwrap();
    bench.frame(cx);
    assert!(
        bench.has(cx, "popup-menu"),
        "clicking File must open the File popup menu"
    );
    bench.press(cx, "down");
    bench.press(cx, "enter");
    bench.wait_has(cx, "New Tab from File menu", ("tab", 0usize));

    let no_menu = AppBench::open(cx, |window, cx| {
        Workspace::new_with_menu_bar(window, cx, false)
    });
    assert!(
        !no_menu.has(cx, "app-menu-bar"),
        "in-window menu bar must be hidden when disabled"
    );
}

#[gpui_kit::test]
async fn active_tab_scrolls_into_view(cx: &mut TestAppContext) {
    let bench = AppBench::open_sized(cx, 800., 500., Workspace::new);
    cx.update_entity(&bench.view, |w, cx| {
        for i in 1..=20 {
            w.open_named_tab(format!("Very Long Tab Title {i} Overflowing"), cx);
        }
    });
    bench.frame(cx);

    // Tab 19 (rightmost, active) must be visible inside tabs-scroll.
    cx.update_window(bench.window.into(), |_, window, _| {
        let scroll = window.find("tabs-scroll").bounds();
        let last = window.find(("tab", 19usize)).bounds();
        assert!(
            last.right() <= scroll.right() + gpui_kit::px(2.)
                && last.left() >= scroll.left() - gpui_kit::px(2.),
            "active last tab {last:?} outside scroll viewport {scroll:?}"
        );
    })
    .unwrap();

    // Selecting tab 0 (leftmost) must scroll it into view.
    cx.update_entity(&bench.view, |w, cx| {
        w.select_tab_for_test(0, cx);
    });
    bench.frame(cx);
    cx.update_window(bench.window.into(), |_, window, _| {
        let scroll = window.find("tabs-scroll").bounds();
        let first = window.find(("tab", 0usize)).bounds();
        assert!(
            first.left() >= scroll.left() - gpui_kit::px(2.)
                && first.right() <= scroll.right() + gpui_kit::px(2.),
            "active first tab {first:?} outside scroll viewport {scroll:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
async fn every_way_out_asks(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;

    let _guard = crate::test_support::serial();
    crate::test_support::isolate_config_dir();
    let _ = std::fs::remove_file(starter_app_config::NotesStore::default_path());

    let bench = AppBench::open(cx, Workspace::new);
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "notes loaded", "notes-empty");

    // 1. Unsaved text in the input: tab close, window close, and Quit all ask.
    bench.click(cx, "notes-input");
    bench.type_text(cx, "Unsaved");

    bench.click(cx, ("close-tab", 0usize));
    assert!(bench.asks(cx), "tab close must ask with unsaved text");
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));

    let should_close = cx
        .update_window(bench.window.into(), |_, window, cx| {
            bench
                .view
                .update(cx, |w, cx| w.on_close_requested(window, cx))
        })
        .unwrap();
    bench.frame(cx);
    assert!(!should_close);
    assert!(bench.asks(cx), "window close must ask with unsaved text");
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));

    let mod_q = if cfg!(target_os = "macos") {
        "cmd-q"
    } else {
        "ctrl-q"
    };
    bench.press(cx, mod_q);
    assert!(bench.asks(cx), "Quit must ask with unsaved text");
    bench.press(cx, mod_q);
    assert!(bench.asks(cx), "second Quit must not open another dialog");
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));

    // 2. Save in flight (input cleared): tab close, window close, and Quit must still ask.
    let latch = crate::test_support::BackgroundLatch::new();
    cx.update(|cx| {
        cx.set_global(crate::notes::TestLatches {
            load: None,
            save: Some(latch.clone()),
        });
    });
    bench.click(cx, "notes-add");
    let start = std::time::Instant::now();
    while !latch.is_entered() {
        bench.frame(cx);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    bench.click(cx, ("close-tab", 0usize));
    assert!(bench.asks(cx), "tab close must ask while saving");
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));

    let should_close = cx
        .update_window(bench.window.into(), |_, window, cx| {
            bench
                .view
                .update(cx, |w, cx| w.on_close_requested(window, cx))
        })
        .unwrap();
    bench.frame(cx);
    assert!(!should_close);
    assert!(bench.asks(cx), "window close must ask while saving");
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));

    bench.press(cx, mod_q);
    assert!(bench.asks(cx), "Quit must ask while saving");
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));

    latch.release();
    bench.wait_has(cx, "note saved", ("note-row", 0usize));
    cx.update(|cx| cx.remove_global::<crate::notes::TestLatches>());

    let should_close = cx
        .update_window(bench.window.into(), |_, window, cx| {
            bench
                .view
                .update(cx, |w, cx| w.on_close_requested(window, cx))
        })
        .unwrap();
    assert!(
        should_close,
        "window may close once nothing is unsaved or saving"
    );
}
