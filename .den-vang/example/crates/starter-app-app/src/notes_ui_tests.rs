use std::fs;

use gpui_kit::TestAppContext;
use starter_app_config::config_dir;

use crate::test_support::{AppBench, isolate_config_dir, serial};
use crate::workspace::Workspace;

#[gpui_kit::test]
async fn a_note_is_added_and_kept(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let _ = fs::remove_file(config_dir().join("notes.json"));

    {
        let bench = AppBench::open(cx, Workspace::new);
        bench.click(cx, "new-tab");
        bench.wait_has(cx, "notes loaded", "notes-empty");

        bench.click(cx, "notes-input");
        bench.type_text(cx, "First note");
        bench.click(cx, "notes-add");
        bench.wait_has(cx, "first note saved", ("note-row", 0usize));

        bench.click(cx, "notes-input");
        bench.type_text(cx, "Second note");
        bench.press(cx, "enter");
        bench.wait_has(cx, "second note saved", ("note-row", 1usize));
    }

    // Reopen window and both notes are still there.
    let bench2 = AppBench::open(cx, Workspace::new);
    bench2.click(cx, "new-tab");
    bench2.wait_has(cx, "notes reloaded", ("note-row", 1usize));
}

#[gpui_kit::test]
async fn loading_is_not_empty(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let _ = fs::remove_file(config_dir().join("notes.json"));

    let latch = crate::test_support::BackgroundLatch::new();
    cx.update(|cx| {
        cx.set_global(crate::notes::TestLatches {
            load: Some(latch.clone()),
            save: None,
        });
    });

    let bench = AppBench::open(cx, Workspace::new);
    bench.click(cx, "new-tab");

    let start = std::time::Instant::now();
    while !latch.is_entered() {
        bench.frame(cx);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    bench.frame(cx);
    assert!(bench.has(cx, "notes-loading"));
    assert!(!bench.has(cx, "notes-empty"));

    latch.release();
    bench.wait_has(cx, "empty state after load", "notes-empty");
    cx.update(|cx| cx.remove_global::<crate::notes::TestLatches>());
}

#[gpui_kit::test]
async fn a_failed_read_can_be_retried(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let path = config_dir().join("notes.json");
    fs::write(&path, "{broken json").unwrap();

    let bench = AppBench::open(cx, Workspace::new);
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "read error", "notes-read-error");

    let mut list = starter_app_core::notes::NoteList::new();
    list.add(starter_app_core::notes::Note::new("1", "Recovered", 1).unwrap());
    let _ = fs::remove_file(&path);
    starter_app_config::NotesStore::new(path)
        .save(&list)
        .unwrap();

    bench.click(cx, "notes-retry");
    bench.wait_has(cx, "recovered note", ("note-row", 0usize));
}

#[gpui_kit::test]
async fn a_failed_save_gives_the_text_back(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let dir = config_dir();
    let path = dir.join("notes.json");
    let _ = fs::remove_file(&path);

    let bench = AppBench::open(cx, Workspace::new);
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "notes loaded", "notes-empty");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        bench.click(cx, "notes-input");
        bench.type_text(cx, "Unsaved draft");
        bench.click(cx, "notes-add");
        let start = std::time::Instant::now();
        while !bench.has(cx, "notes-save-error") {
            bench.frame(cx);
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();

        // Text was returned to the input, so clicking Add now saves it.
        bench.click(cx, "notes-add");
        bench.wait_has(cx, "saved after retry", ("note-row", 0usize));
    }
}

#[gpui_kit::test]
async fn add_is_locked_while_saving(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;

    let _guard = serial();
    isolate_config_dir();
    let _ = fs::remove_file(config_dir().join("notes.json"));

    let latch = crate::test_support::BackgroundLatch::new();
    cx.update(|cx| {
        cx.set_global(crate::notes::TestLatches {
            load: None,
            save: Some(latch.clone()),
        });
    });

    let bench = AppBench::open(cx, Workspace::new);
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "notes loaded", "notes-empty");

    bench.click(cx, "notes-input");
    bench.type_text(cx, "Only once");
    bench.click(cx, "notes-add");

    let start = std::time::Instant::now();
    while !latch.is_entered() {
        bench.frame(cx);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    bench.frame(cx);

    bench.click(cx, "notes-input");
    bench.type_text(cx, "Second while saving");
    bench.frame(cx);

    let disabled = cx
        .update_window(bench.window.into(), |_, window, _| {
            window.find("notes-add").disabled()
        })
        .unwrap();
    assert_eq!(
        disabled,
        Some(true),
        "Add button must be disabled while saving even with new text"
    );

    bench.click(cx, "notes-add");
    bench.press(cx, "enter");

    latch.release();
    bench.wait_has(cx, "one note added", ("note-row", 0usize));
    assert!(
        !bench.has(cx, ("note-row", 1usize)),
        "second save must not run while first is in flight"
    );
    cx.update(|cx| cx.remove_global::<crate::notes::TestLatches>());

    // New text typed while saving remained in the input and can be added now.
    bench.click(cx, "notes-add");
    bench.wait_has(
        cx,
        "second note added after save finishes",
        ("note-row", 1usize),
    );
}

#[gpui_kit::test]
async fn deleting_asks_first(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let path = config_dir().join("notes.json");
    let _ = fs::remove_file(&path);
    let mut list = starter_app_core::notes::NoteList::new();
    list.add(starter_app_core::notes::Note::new("1", "Delete me", 1).unwrap());
    starter_app_config::NotesStore::new(path.clone())
        .save(&list)
        .unwrap();

    let bench = AppBench::open(cx, Workspace::new);
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "note loaded", ("note-row", 0usize));

    bench.click(cx, ("note-delete", 0usize));
    assert!(bench.asks(cx));
    bench.click(cx, "confirm-cancel");
    assert!(!bench.asks(cx));
    assert!(bench.has(cx, ("note-row", 0usize)));

    bench.click(cx, ("note-delete", 0usize));
    assert!(bench.asks(cx));
    bench.click(cx, "confirm-delete");

    bench.wait_has(cx, "empty after delete", "notes-empty");
    let on_disk = starter_app_config::NotesStore::new(path).load().unwrap();
    assert!(on_disk.items().is_empty());
}

#[gpui_kit::test]
async fn long_text_keeps_the_buttons(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;

    let _guard = serial();
    isolate_config_dir();
    let path = config_dir().join("notes.json");
    let _ = fs::remove_file(&path);
    let mut list = starter_app_core::notes::NoteList::new();
    list.add(starter_app_core::notes::Note::new("1", "short", 1).unwrap());
    list.add(starter_app_core::notes::Note::new("2", &"x".repeat(2000), 2).unwrap());
    starter_app_config::NotesStore::new(path)
        .save(&list)
        .unwrap();

    let bench = AppBench::open_sized(cx, 800., 500., Workspace::new);
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "notes loaded", ("note-row", 1usize));

    cx.update_window(bench.window.into(), |_, window, _| {
        let add_bounds = window.find("notes-add").bounds();
        let del_bounds = window.find(("note-delete", 0usize)).bounds();
        assert!(add_bounds.right() <= gpui_kit::px(800.));
        assert!(add_bounds.bottom() <= gpui_kit::px(500.));
        assert!(del_bounds.right() <= gpui_kit::px(800.));
        assert!(del_bounds.bottom() <= gpui_kit::px(500.));

        let long_h = window.find(("note-row", 0usize)).bounds().size.height;
        let short_h = window.find(("note-row", 1usize)).bounds().size.height;
        assert_eq!(long_h, short_h, "long note row must not grow taller");
    })
    .unwrap();
}

#[gpui_kit::test]
async fn two_tabs_share_the_notes(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let path = config_dir().join("notes.json");
    let _ = fs::remove_file(&path);

    let bench = AppBench::open(cx, Workspace::new);
    // Open two Notes tabs.
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "first tab loaded", "notes-empty");
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "second tab loaded", "notes-empty");

    // Add a note in tab 1 (currently active).
    bench.click(cx, "notes-input");
    bench.type_text(cx, "From tab two");
    bench.click(cx, "notes-add");
    bench.wait_has(cx, "note from tab 2", ("note-row", 0usize));

    // Switch to tab 0 -> it must already see "From tab two", then add "From tab one".
    bench.click(cx, ("tab", 0usize));
    assert!(bench.has(cx, ("note-row", 0usize)));
    bench.click(cx, "notes-input");
    bench.type_text(cx, "From tab one");
    bench.click(cx, "notes-add");
    bench.wait_has(cx, "second note in tab 1", ("note-row", 1usize));

    // Switch back to tab 1 -> it must see both notes, then delete one.
    bench.click(cx, ("tab", 1usize));
    assert!(bench.has(cx, ("note-row", 1usize)));
    bench.click(cx, ("note-delete", 0usize));
    bench.click(cx, "confirm-delete");
    bench.wait(cx, "deleted in tab 1", |w| {
        let _ = w;
        true
    });
    // Wait until row 1 disappears in tab 1.
    let start = std::time::Instant::now();
    while bench.has(cx, ("note-row", 1usize)) {
        bench.frame(cx);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // Switch to tab 0 -> only 1 note remains there too, and 1 note on disk.
    bench.click(cx, ("tab", 0usize));
    assert!(bench.has(cx, ("note-row", 0usize)));
    assert!(!bench.has(cx, ("note-row", 1usize)));
    let on_disk = starter_app_config::NotesStore::new(path).load().unwrap();
    assert_eq!(on_disk.items().len(), 1);
}

#[gpui_kit::test]
async fn typing_during_a_failed_save_is_kept(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let dir = config_dir();
    let path = dir.join("notes.json");
    let _ = fs::remove_file(&path);

    let latch = crate::test_support::BackgroundLatch::new();
    cx.update(|cx| {
        cx.set_global(crate::notes::TestLatches {
            load: None,
            save: Some(latch.clone()),
        });
    });

    let bench = AppBench::open(cx, Workspace::new);
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "notes loaded", "notes-empty");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        bench.click(cx, "notes-input");
        bench.type_text(cx, "First draft");
        bench.click(cx, "notes-add");

        let start = std::time::Instant::now();
        while !latch.is_entered() {
            bench.frame(cx);
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        // User keeps typing while the first save is still in flight.
        bench.click(cx, "notes-input");
        bench.type_text(cx, "Second draft");

        latch.release();
        let start = std::time::Instant::now();
        while !bench.has(cx, "notes-save-error") {
            bench.frame(cx);
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        cx.update(|cx| cx.remove_global::<crate::notes::TestLatches>());

        // Both the failed note and the text typed during the save must still be in the input.
        bench.click(cx, "notes-add");
        bench.wait_has(cx, "saved merged text", ("note-row", 0usize));
        let on_disk = starter_app_config::NotesStore::new(path).load().unwrap();
        let saved = &on_disk.items()[0].text;
        assert_eq!(saved, "First draft Second draft");
    }
}

#[gpui_kit::test]
async fn error_shows_only_in_acting_tab(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let dir = config_dir();
    let path = dir.join("notes.json");
    let _ = fs::remove_file(&path);

    let bench = AppBench::open(cx, Workspace::new);
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "tab 0 loaded", "notes-empty");
    bench.click(cx, "new-tab");
    bench.wait_has(cx, "tab 1 loaded", "notes-empty");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        bench.click(cx, "notes-input");
        bench.type_text(cx, "Fail add");
        bench.click(cx, "notes-add");
        let start = std::time::Instant::now();
        while !bench.has(cx, "notes-save-error") {
            bench.frame(cx);
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        // Other tab must not show the add error.
        bench.click(cx, ("tab", 0usize));
        assert!(
            !bench.has(cx, "notes-save-error"),
            "add error must not appear in another tab"
        );

        // Save a note cleanly, then fail a delete in tab 1.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        bench.click(cx, ("tab", 1usize));
        bench.click(cx, "notes-add");
        bench.wait_has(cx, "note saved", ("note-row", 0usize));

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        bench.click(cx, ("note-delete", 0usize));
        bench.click(cx, "confirm-delete");
        let start = std::time::Instant::now();
        while !bench.has(cx, "notes-save-error") {
            bench.frame(cx);
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();

        bench.click(cx, ("tab", 0usize));
        assert!(
            !bench.has(cx, "notes-save-error"),
            "delete error must not appear in another tab"
        );
    }
}
