//! Rowlens — a fast, native database IDE.

mod ai;
mod assets;
mod bookmarks;
mod column_filter;
mod completion;
mod confirm;
mod connection_manager;
mod connections;
mod console;
#[cfg(test)]
mod console_ui_tests;
mod contrast;
mod dashboard;
mod data_tools;
mod databases;
mod ddl_viewer;
#[cfg(test)]
mod designer_db_tests;
mod diagram_view;
mod dump_view;
mod edit;
mod explorer;
mod grid;
#[cfg(test)]
mod highlight_tests;
mod history;
mod icons;
mod import_view;
mod inspections;
#[cfg(target_os = "linux")]
mod linux_session;
mod live_input;
mod menus;
mod metadata;
mod motion;
mod objects;
mod palette;
mod pick;
mod pointer;
mod query_builder_view;
mod restore_view;
mod results;
mod runtime;
mod search_menu;
mod settings;
mod slots;
mod table_designer;
#[cfg(test)]
mod test_support;
mod theme;
mod tool_ui;
mod tools;
mod updater;
mod workspace;
#[cfg(target_os = "linux")]
mod x11_startup;

use gpui_kit::*;
use rowlens_config::Settings;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::prelude::*;

use crate::workspace::Workspace;

gpui_kit::actions!(
    rowlens,
    [
        RunStatement,
        RunScript,
        CancelQuery,
        CommitTransaction,
        RollbackTransaction,
        NewConsole,
        CloseConsole,
        MoveTabLeft,
        MoveTabRight,
        CopySelection,
        PasteRows,
        EditCell,
        CancelCellEdit,
        SubmitEdits,
        ShowHistory,
        OpenSettings,
        FormatSql,
        ExplainQuery,
        ExplainAnalyze,
        RenameSymbol,
        AskAi,
        AddBookmark,
        FocusExplorerSearch,
        Quit,
        // Menu bar entries.
        ShowAbout,
        CheckForUpdates,
        OpenConnections,
        ImportConnections,
        ToggleAiPanel,
        OpenLogFile,
        OpenDocs,
        ReportIssue,
        ToggleFullScreen,
        MinimizeWindow,
        ZoomWindow,
        HideApp,
        HideOtherApps,
        OpenDashboard,
        OpenSqlDiff,
        OpenSavedQueries,
        OpenSchemaCompare,
        OpenDataCompare,
        OpenDataTransfer,
        OpenErDiagram,
        OpenQueryBuilder,
        ImportData,
        DumpDatabase,
        RestoreDatabase,
        OpenCommandPalette,
        OpenQuickOpen
    ]
);

/// `cmd-` on macOS, `ctrl-` elsewhere. `KeyBinding::new` only accepts explicit
/// modifiers, not GPUI's dynamic `secondary-` alias.
macro_rules! primary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// Human-readable primary shortcut label (`Cmd+...` on macOS, `Ctrl+...` elsewhere).
#[cfg(target_os = "macos")]
macro_rules! primary_label {
    ($key:literal) => {
        concat!("Cmd+", $key)
    };
}

/// Human-readable primary shortcut label (`Cmd+...` on macOS, `Ctrl+...` elsewhere).
#[cfg(not(target_os = "macos"))]
macro_rules! primary_label {
    ($key:literal) => {
        concat!("Ctrl+", $key)
    };
}

pub(crate) use primary_label;

const USAGE: &str = "\
Rowlens — a fast, native database IDE

Usage: rowlens [--version] [--help]

Environment:
  ROWLENS_CONFIG_DIR     where settings, connections and history live
  ROWLENS_DATABASE_URL   connect to this URL at startup (not saved; reuses a
                         saved connection to the same place)
  ROWLENS_BACKEND        `x11` keeps X11 on a Wayland session (Linux)
  RUST_LOG              log filter, e.g. `info,rowlens=debug`
";

/// Where `rowlens.log` is written.
pub(crate) fn log_file_path() -> Option<std::path::PathBuf> {
    dirs::state_dir()
        .or_else(dirs::cache_dir)
        .map(|d| d.join("rowlens").join("rowlens.log"))
}

/// Log to stderr and to `rowlens.log` in the state directory (a packaged app
/// has no terminal, so the file is where problems can be found).
fn init_logging() -> Option<std::path::PathBuf> {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,rowlens=debug"));
    let log_path = log_file_path();
    let file = log_path.as_ref().and_then(|path| {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::File::create(path).ok()
    });
    let file_layer = file.map(|f| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(f))
    });
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(file_layer)
        .init();
    log_path
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("rowlens {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("--help" | "-h") => {
            print!("{USAGE}");
            return;
        }
        Some(other) => {
            eprintln!("rowlens: unknown argument `{other}`\n\n{USAGE}");
            std::process::exit(2);
        }
        None => {}
    }
    // Before any thread starts: it sets an environment variable.
    #[cfg(target_os = "linux")]
    linux_session::ensure_wayland_display();
    let log_path = init_logging();
    rowlens_updater::cleanup_old_binaries();
    tracing::info!(
        "Rowlens {} starting (log: {})",
        env!("CARGO_PKG_VERSION"),
        log_path.map_or("stderr only".into(), |p| p.display().to_string())
    );
    let (loaded, settings_error) = Settings::load(&Settings::default_path());

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            assets::load_fonts(cx);

            cx.bind_keys([
                KeyBinding::new(primary!("enter"), RunStatement, Some("Workspace")),
                KeyBinding::new(primary!("shift-enter"), RunScript, Some("Workspace")),
                KeyBinding::new(primary!("."), CancelQuery, Some("Workspace")),
                KeyBinding::new(primary!("alt-enter"), CommitTransaction, Some("Workspace")),
                KeyBinding::new(
                    primary!("alt-backspace"),
                    RollbackTransaction,
                    Some("Workspace"),
                ),
                KeyBinding::new(primary!("t"), NewConsole, Some("Workspace")),
                KeyBinding::new(primary!("w"), CloseConsole, Some("Workspace")),
                KeyBinding::new("ctrl-shift-pageup", MoveTabLeft, Some("Workspace")),
                KeyBinding::new("ctrl-shift-pagedown", MoveTabRight, Some("Workspace")),
                KeyBinding::new(primary!("alt-e"), ShowHistory, Some("Workspace")),
                KeyBinding::new(primary!(","), OpenSettings, Some("Workspace")),
                KeyBinding::new(primary!("alt-l"), FormatSql, Some("Workspace")),
                KeyBinding::new(primary!("e"), ExplainQuery, Some("Workspace")),
                KeyBinding::new(primary!("shift-e"), ExplainAnalyze, Some("Workspace")),
                KeyBinding::new("shift-f6", RenameSymbol, Some("Workspace")),
                KeyBinding::new(primary!("i"), AskAi, Some("Workspace")),
                KeyBinding::new(primary!("d"), AddBookmark, Some("Workspace")),
                KeyBinding::new(primary!("k"), FocusExplorerSearch, Some("Workspace")),
                KeyBinding::new(primary!("alt-f"), FocusExplorerSearch, Some("Workspace")),
                KeyBinding::new(primary!("shift-p"), OpenCommandPalette, Some("Workspace")),
                KeyBinding::new(primary!("p"), OpenQuickOpen, Some("Workspace")),
                KeyBinding::new(primary!("c"), CopySelection, Some("ResultGrid")),
                KeyBinding::new(primary!("v"), PasteRows, Some("ResultGrid")),
                KeyBinding::new("f2", EditCell, Some("ResultGrid")),
                KeyBinding::new(primary!("s"), SubmitEdits, Some("ResultGrid")),
                KeyBinding::new("escape", CancelCellEdit, Some("ResultGrid > Input")),
                // Built in on macOS; elsewhere only Ctrl+Y is.
                #[cfg(not(target_os = "macos"))]
                KeyBinding::new(
                    "ctrl-shift-z",
                    gpui_kit::component::input::Redo,
                    Some("Input"),
                ),
                // Quick fixes and refactorings (Alt+Enter).
                KeyBinding::new(
                    "alt-enter",
                    gpui_kit::component::input::ToggleCodeActions,
                    Some("Input && mode == editor"),
                ),
                // The editor binds Ctrl+. to code actions; keep it as Cancel.
                KeyBinding::new(primary!("."), CancelQuery, Some("Input && mode == editor")),
                KeyBinding::new(
                    "ctrl-space",
                    gpui_kit::component::input::ShowCompletions,
                    Some("Input && mode == editor"),
                ),
                // macOS uses Ctrl+Space to switch input sources (e.g. to a
                // Vietnamese or Japanese keyboard), so it never reaches the
                // app there: offer Alt+Space too.
                KeyBinding::new(
                    "alt-space",
                    gpui_kit::component::input::ShowCompletions,
                    Some("Input && mode == editor"),
                ),
                KeyBinding::new(primary!("q"), Quit, None),
            ]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            #[cfg(target_os = "macos")]
            {
                cx.on_action(|_: &HideApp, cx| cx.hide());
                cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
            }
            menus::install(cx);

            let window_state = loaded.window;
            cx.set_global(settings::AppSettings(loaded.clone()));
            let updater_entity = cx.new(|_| updater::Updater::new());
            cx.set_global(updater::AppUpdater(updater_entity));
            if let Some(e) = settings_error {
                cx.set_global(settings::SettingsLoadError(e));
            }

            let (width, height) = window_state.map_or((1280., 800.), |w| (w.width, w.height));
            let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
            let window_bounds = if window_state.is_some_and(|w| w.maximized) {
                WindowBounds::Maximized(bounds)
            } else {
                WindowBounds::Windowed(bounds)
            };
            let mut options = gpui_kit::component::TitleBar::window_options();
            options.window_bounds = Some(window_bounds);
            options.window_min_size = Some(size(px(800.), px(500.)));
            options.app_id = Some("rowlens".into());
            if let Some(titlebar) = options.titlebar.as_mut() {
                titlebar.title = Some("Rowlens".into());
            }

            gpui_kit::open_window(options, cx, |window, cx| {
                #[cfg(target_os = "linux")]
                x11_startup::finish_startup_notification(window);
                settings::apply_appearance(window, cx);
                cx.new(|cx| Workspace::new(window, cx))
            })
            .expect("failed to open the main window");
            cx.activate(true);
        });
}
