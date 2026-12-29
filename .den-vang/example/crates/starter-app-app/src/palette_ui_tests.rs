use gpui_kit::{AppContext as _, MenuItem, TestAppContext};

use crate::menus;
use crate::test_support::AppBench;
use crate::workspace::Workspace;

fn collect_actions<'a>(items: &'a [MenuItem], out: &mut Vec<&'a dyn gpui_kit::Action>) {
    for item in items {
        match item {
            MenuItem::Action { action, .. } => out.push(&**action),
            MenuItem::Submenu(sub) => collect_actions(&sub.items, out),
            MenuItem::Separator | MenuItem::SystemMenu(_) => {}
        }
    }
}

#[gpui_kit::test]
async fn every_menu_command_has_a_handler(cx: &mut TestAppContext) {
    let bench = AppBench::open(cx, Workspace::new);
    for macos in [true, false] {
        let menu_list = menus::app_menus(macos);
        assert!(!menu_list.is_empty());
        let mut actions = Vec::new();
        for menu in &menu_list {
            collect_actions(&menu.items, &mut actions);
        }
        assert!(!actions.is_empty());
        for action in actions {
            let name = action.name();
            if matches!(
                name,
                "input::Undo"
                    | "input::Redo"
                    | "starter_app::HideApp"
                    | "starter_app::HideOtherApps"
                    | "starter_app::Quit"
            ) {
                continue;
            }
            let handled = cx
                .update_window(bench.window.into(), |_, window, cx| {
                    window.is_action_available(action, cx)
                })
                .unwrap();
            assert!(
                handled,
                "menu action `{name}` (macos={macos}) has no handler in Workspace"
            );
        }
    }
}

#[gpui_kit::test]
async fn the_palette_runs_a_command(cx: &mut TestAppContext) {
    let bench = AppBench::open(cx, Workspace::new);
    let mod_shift_p = if cfg!(target_os = "macos") {
        "cmd-shift-p"
    } else {
        "ctrl-shift-p"
    };

    // Open palette, type "new tab", press Enter -> opens a new tab and closes palette.
    bench.press(cx, mod_shift_p);
    assert!(bench.has(cx, "palette-input"));
    bench.type_text(cx, "new tab");
    bench.press(cx, "enter");
    assert!(!bench.has(cx, "palette-input"));
    assert!(bench.has(cx, ("tab", 0usize)));

    // Open palette, type non-matching text -> shows empty message; Esc closes and returns focus.
    bench.press(cx, mod_shift_p);
    assert!(bench.has(cx, "palette-input"));
    bench.type_text(cx, "zzzznotfound");
    assert!(bench.has(cx, "palette-empty"));
    bench.press(cx, "escape");
    assert!(!bench.has(cx, "palette-input"));

    // Focus returned to Workspace so Mod+T works immediately.
    bench.press(
        cx,
        if cfg!(target_os = "macos") {
            "cmd-t"
        } else {
            "ctrl-t"
        },
    );
    assert!(bench.has(cx, ("tab", 1usize)));
}
