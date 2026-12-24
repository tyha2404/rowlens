//! The application menu bar.
//!
//! macOS shows it natively at the top of the screen. Linux (and Windows) has
//! no global menu, so the same menus are drawn inside the window by
//! `AppMenuBar` (created in `Workspace::new`, drawn by `Workspace::render`).
//! Shortcuts shown next to the items come from the keymap bound in `main.rs`,
//! so there is one place to change them.
//!
//! Items run actions that the focused view handles. On macOS an item whose
//! action has no handler at the moment (a grid action while the editor has
//! focus) is greyed out by the system; the Tools items that need a SQL
//! connection do have a handler and say so with a notification instead.

use gpui_kit::{Action, App, Menu, MenuItem, SystemMenuType};

use gpui_kit::component::input::{Redo, Undo};

use crate::{
    AddBookmark, AskAi, CancelQuery, CheckForUpdates, CloseConsole, CommitTransaction,
    CopySelection, DumpDatabase, EditCell, ExplainAnalyze, ExplainQuery, FocusExplorerSearch,
    FormatSql, HideApp, HideOtherApps, ImportConnections, ImportData, MinimizeWindow, MoveTabLeft,
    MoveTabRight, NewConsole, OpenCommandPalette, OpenConnections, OpenDashboard, OpenDataCompare,
    OpenDataTransfer, OpenDocs, OpenErDiagram, OpenLogFile, OpenQueryBuilder, OpenQuickOpen,
    OpenSavedQueries, OpenSchemaCompare, OpenSettings, OpenSqlDiff, PasteRows, Quit, RenameSymbol,
    ReportIssue, RestoreDatabase, RollbackTransaction, RunScript, RunStatement, ShowAbout,
    ShowHistory, SubmitEdits, ToggleAiPanel, ToggleFullScreen, ZoomWindow,
};

/// Set the menus of the app. On platforms without a native menu bar they are
/// also handed to `AppMenuBar`, which reads them from the global state.
pub fn install(cx: &mut App) {
    cx.set_menus(app_menus(cfg!(target_os = "macos")));
    #[cfg(not(target_os = "macos"))]
    {
        let menus = cx.get_menus().unwrap_or_default();
        gpui_kit::base::GlobalState::global_mut(cx).set_app_menus(menus);
    }
}

/// Every menu of the bar. `macos` selects the macOS conventions: an
/// application menu that holds About, Settings and Quit, and a Window menu.
/// Elsewhere those items live in File and Help.
pub fn app_menus(macos: bool) -> Vec<Menu> {
    let mut menus = Vec::new();
    if macos {
        menus.push(Menu::new("Rowlens").items([
            MenuItem::action("About Rowlens", ShowAbout),
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Rowlens", HideApp),
            MenuItem::action("Hide Others", HideOtherApps),
            MenuItem::separator(),
            MenuItem::action("Quit Rowlens", Quit),
        ]));
    }

    let mut file = vec![
        MenuItem::action("New Console", NewConsole),
        MenuItem::action("Connections…", OpenConnections),
        MenuItem::action("Import Connections…", ImportConnections),
        MenuItem::separator(),
        MenuItem::action("Close Tab", CloseConsole),
    ];
    if !macos {
        file.extend([
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Quit", Quit),
        ]);
    }
    menus.push(Menu::new("File").items(file));

    menus.push(Menu::new("Edit").items([
        MenuItem::action("Undo", Undo),
        MenuItem::action("Redo", Redo),
        MenuItem::separator(),
        MenuItem::action("Copy", CopySelection),
        MenuItem::action("Paste Rows", PasteRows),
        MenuItem::separator(),
        MenuItem::action("Edit Cell", EditCell),
        MenuItem::action("Submit Edits", SubmitEdits),
        MenuItem::separator(),
        MenuItem::action("Add to Saved Queries", AddBookmark),
        MenuItem::action("Find in Explorer", FocusExplorerSearch),
    ]));

    menus.push(Menu::new("Query").items([
        MenuItem::action("Run Statement", RunStatement),
        MenuItem::action("Run Script", RunScript),
        MenuItem::action("Cancel", CancelQuery),
        MenuItem::separator(),
        MenuItem::action("Commit", CommitTransaction),
        MenuItem::action("Rollback", RollbackTransaction),
        MenuItem::separator(),
        MenuItem::action("Explain", ExplainQuery),
        MenuItem::action("Explain Analyze", ExplainAnalyze),
        MenuItem::separator(),
        MenuItem::action("Format SQL", FormatSql),
        MenuItem::action("Rename Symbol", RenameSymbol),
    ]));

    menus.push(Menu::new("Tools").items([
        MenuItem::action("Dashboard", OpenDashboard),
        MenuItem::action("SQL Diff", OpenSqlDiff),
        MenuItem::action("Saved Queries", OpenSavedQueries),
        MenuItem::separator(),
        MenuItem::action("Schema Compare", OpenSchemaCompare),
        MenuItem::action("Data Compare", OpenDataCompare),
        MenuItem::action("Data Transfer", OpenDataTransfer),
        MenuItem::separator(),
        MenuItem::action("ER Diagram", OpenErDiagram),
        MenuItem::action("Query Builder", OpenQueryBuilder),
        MenuItem::separator(),
        MenuItem::action("Import Data…", ImportData),
        MenuItem::action("Dump / Backup…", DumpDatabase),
        MenuItem::action("Restore…", RestoreDatabase),
        MenuItem::separator(),
        MenuItem::action("Query History", ShowHistory),
        MenuItem::action("AI Assistant", AskAi),
    ]));

    menus.push(Menu::new("View").items([
        MenuItem::action("Command Palette…", OpenCommandPalette),
        MenuItem::action("Quick Open…", OpenQuickOpen),
        MenuItem::separator(),
        MenuItem::action("Move Tab Left", MoveTabLeft),
        MenuItem::action("Move Tab Right", MoveTabRight),
        MenuItem::separator(),
        MenuItem::action("Toggle AI Panel", ToggleAiPanel),
        MenuItem::action("Toggle Full Screen", ToggleFullScreen),
    ]));

    if macos {
        menus.push(Menu::new("Window").items([
            MenuItem::action("Minimize", MinimizeWindow),
            MenuItem::action("Zoom", ZoomWindow),
        ]));
    }

    let mut help = vec![
        MenuItem::action("Documentation", OpenDocs),
        MenuItem::action("Report an Issue", ReportIssue),
        MenuItem::action("Show Log File", OpenLogFile),
    ];
    if !macos {
        help.extend([
            MenuItem::separator(),
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::action("About Rowlens", ShowAbout),
        ]);
    }
    menus.push(Menu::new("Help").items(help));
    menus
}

/// Every menu item as a palette command: `(label, menu, action)`. Separators,
/// system submenus and the palette's own entry are left out.
pub fn command_entries(macos: bool) -> Vec<(String, String, Box<dyn Action>)> {
    let mut entries = Vec::new();
    for menu in app_menus(macos) {
        for item in menu.items {
            if let MenuItem::Action { name, action, .. } = item
                && action.as_any().type_id() != std::any::TypeId::of::<OpenCommandPalette>()
            {
                entries.push((name.to_string(), menu.name.to_string(), action));
            }
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(menus: &[Menu]) -> Vec<String> {
        menus.iter().map(|m| m.name.to_string()).collect()
    }

    #[test]
    fn macos_has_app_and_window_menus() {
        let menus = app_menus(true);
        let n = names(&menus);
        assert_eq!(n.first().map(String::as_str), Some("Rowlens"));
        assert!(n.contains(&"Window".to_string()));
    }

    #[test]
    fn other_platforms_put_about_and_quit_in_file_and_help() {
        let menus = app_menus(false);
        let n = names(&menus);
        assert!(!n.contains(&"Rowlens".to_string()));
        assert!(!n.contains(&"Window".to_string()));
        for needed in ["File", "Help"] {
            assert!(n.contains(&needed.to_string()));
        }
        // No Hide / Services entries: they exist on macOS only.
        let labels = menus
            .iter()
            .flat_map(|m| m.items.iter())
            .filter_map(|i| match i {
                MenuItem::Action { name, .. } => Some(name.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(labels.contains(&"Quit".to_string()));
        assert!(labels.contains(&"About Rowlens".to_string()));
        assert!(!labels.iter().any(|l| l.starts_with("Hide")));
    }

    #[test]
    fn menus_are_well_formed() {
        for macos in [true, false] {
            let menus = app_menus(macos);
            let n = names(&menus);
            let mut unique = n.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), n.len(), "duplicate menu names: {n:?}");
            for menu in &menus {
                assert!(!menu.items.is_empty(), "{} is empty", menu.name);
                assert!(
                    !matches!(menu.items.first(), Some(MenuItem::Separator)),
                    "{} starts with a separator",
                    menu.name
                );
                assert!(
                    !matches!(menu.items.last(), Some(MenuItem::Separator)),
                    "{} ends with a separator",
                    menu.name
                );
                for pair in menu.items.windows(2) {
                    assert!(
                        !(matches!(pair[0], MenuItem::Separator)
                            && matches!(pair[1], MenuItem::Separator)),
                        "{} has two separators in a row",
                        menu.name
                    );
                }
            }
        }
    }
}
