//! Application menu bar and single-source command declarations.

use gpui_kit::component::input::{Redo, Undo};
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, SystemMenuType};

use crate::app_info::APP_NAME;
use crate::{
    CloseTab, HideApp, HideOtherApps, MoveTabLeft, MoveTabRight, NewTab, OpenCommandPalette,
    OpenLogFile, OpenSettings, Quit, ShowAbout, primary, primary_label,
};

/// Single-source command metadata shared by keybindings, menus, and the command palette.
pub(crate) struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
    pub make_action: fn() -> Box<dyn Action>,
    pub make_binding: Option<fn() -> KeyBinding>,
    pub make_menu_item: fn(String) -> MenuItem,
}

macro_rules! cmd {
    ($id:literal, $label:literal, $action:expr, $keystroke:expr, $shortcut:expr, $ctx:expr) => {
        CommandSpec {
            id: $id,
            label: $label,
            shortcut: $shortcut,
            make_action: || $action.boxed_clone(),
            make_binding: Some(|| KeyBinding::new($keystroke, $action, $ctx)),
            make_menu_item: |label| MenuItem::action(label, $action),
        }
    };
    ($id:literal, $label:literal, $action:expr) => {
        CommandSpec {
            id: $id,
            label: $label,
            shortcut: None,
            make_action: || $action.boxed_clone(),
            make_binding: None,
            make_menu_item: |label| MenuItem::action(label, $action),
        }
    };
}

pub(crate) fn commands() -> &'static [CommandSpec] {
    &[
        cmd!(
            "new-tab",
            "New Tab",
            NewTab,
            primary!("t"),
            Some(primary_label!("T")),
            Some("Workspace")
        ),
        cmd!(
            "close-tab",
            "Close Tab",
            CloseTab,
            primary!("w"),
            Some(primary_label!("W")),
            Some("Workspace")
        ),
        cmd!(
            "move-tab-left",
            "Move Tab Left",
            MoveTabLeft,
            "ctrl-shift-pageup",
            Some("Ctrl+Shift+PageUp"),
            Some("Workspace")
        ),
        cmd!(
            "move-tab-right",
            "Move Tab Right",
            MoveTabRight,
            "ctrl-shift-pagedown",
            Some("Ctrl+Shift+PageDown"),
            Some("Workspace")
        ),
        cmd!(
            "command-palette",
            "Command Palette",
            OpenCommandPalette,
            primary!("shift-p"),
            Some(primary_label!("Shift+P")),
            Some("Workspace")
        ),
        cmd!(
            "settings",
            "Settings",
            OpenSettings,
            primary!(","),
            Some(primary_label!(",")),
            Some("Workspace")
        ),
        cmd!("open-log", "Open Log File", OpenLogFile),
        cmd!("about", "About", ShowAbout),
        cmd!(
            "quit",
            "Quit",
            Quit,
            primary!("q"),
            Some(primary_label!("Q")),
            None
        ),
    ]
}

pub(crate) fn command(id: &str) -> &'static CommandSpec {
    commands()
        .iter()
        .find(|c| c.id == id)
        .expect("declared command")
}

pub(crate) fn key_bindings() -> Vec<KeyBinding> {
    commands()
        .iter()
        .filter_map(|cmd| cmd.make_binding.map(|f| f()))
        .collect()
}

pub fn install(cx: &mut App) {
    cx.set_menus(app_menus(cfg!(target_os = "macos")));
    let menus = cx.get_menus().unwrap_or_default();
    gpui_kit::base::GlobalState::global_mut(cx).set_app_menus(menus);
}

pub fn app_menus(macos: bool) -> Vec<Menu> {
    let item = |id: &str, label: &str| (command(id).make_menu_item)(label.to_owned());

    let mut menus = Vec::new();
    if macos {
        menus.push(Menu::new(APP_NAME).items([
            item("about", &format!("About {APP_NAME}")),
            MenuItem::separator(),
            item("settings", "Settings…"),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(format!("Hide {APP_NAME}"), HideApp),
            MenuItem::action("Hide Others", HideOtherApps),
            MenuItem::separator(),
            item("quit", &format!("Quit {APP_NAME}")),
        ]));
    }

    let mut file = vec![
        item("new-tab", command("new-tab").label),
        MenuItem::separator(),
        item("close-tab", command("close-tab").label),
    ];
    if !macos {
        file.extend([
            MenuItem::separator(),
            item("settings", "Settings…"),
            MenuItem::separator(),
            item("quit", command("quit").label),
        ]);
    }
    menus.push(Menu::new("File").items(file));

    menus.push(Menu::new("Edit").items([
        MenuItem::action("Undo", Undo),
        MenuItem::action("Redo", Redo),
    ]));

    menus.push(Menu::new("View").items([
        item("command-palette", "Command Palette…"),
        MenuItem::separator(),
        item("move-tab-left", command("move-tab-left").label),
        item("move-tab-right", command("move-tab-right").label),
    ]));

    let mut help = vec![item("open-log", command("open-log").label)];
    if !macos {
        help.extend([
            MenuItem::separator(),
            item("about", &format!("About {APP_NAME}")),
        ]);
    }
    menus.push(Menu::new("Help").items(help));

    menus
}
