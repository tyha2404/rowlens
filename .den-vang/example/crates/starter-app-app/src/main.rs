//! Starter App desktop application entry point.

mod app_info;
mod assets;
mod confirm;
mod contrast;
mod icons;
#[cfg(unix)]
mod linux_session;
mod live_input;
mod menus;
mod motion;
mod notes;
mod notes_model;
#[cfg(test)]
mod notes_ui_tests;
mod palette;
#[cfg(test)]
mod palette_ui_tests;
mod pointer;
mod runtime;
mod settings;
#[cfg(test)]
mod settings_ui_tests;
mod status_bar;
mod tabs_bar;
#[cfg(test)]
mod test_support;
mod theme;
mod tool_ui;
mod workspace;
#[cfg(test)]
mod workspace_ui_tests;
#[cfg(target_os = "linux")]
mod x11_startup;

use gpui_kit::*;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::prelude::*;

use crate::app_info::{APP_ID, APP_NAME, APP_VERSION};
use crate::workspace::Workspace;

gpui_kit::actions!(
    starter_app,
    [
        NewTab,
        CloseTab,
        MoveTabLeft,
        MoveTabRight,
        OpenCommandPalette,
        OpenSettings,
        OpenLogFile,
        ShowAbout,
        HideApp,
        HideOtherApps,
        Quit
    ]
);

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

/// `cmd-` on macOS, `ctrl-` elsewhere.
macro_rules! primary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

pub(crate) use primary;

fn usage() -> String {
    format!(
        "\
{APP_NAME}

Usage: {APP_ID} [--version] [--help]

Environment:
  STARTER_APP_CONFIG_DIR   where settings and app data live
  RUST_LOG                 log filter, e.g. `info,{id}=debug`
",
        id = APP_ID.replace('-', "_")
    )
}

/// Where `{APP_ID}.log` is written.
pub(crate) fn log_file_path() -> Option<std::path::PathBuf> {
    dirs::state_dir()
        .or_else(dirs::cache_dir)
        .map(|d| d.join(APP_ID).join(format!("{APP_ID}.log")))
}

/// Log to stderr and to `{APP_ID}.log` in the state directory.
fn init_logging() -> Option<std::path::PathBuf> {
    let default_filter = format!("info,{}=debug", APP_ID.replace('-', "_"));
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));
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

/// Shared UI startup called by `main` and UI tests.
pub(crate) fn init_ui(cx: &mut App) {
    gpui_kit::init(cx);
    assets::load_fonts(cx);
    if theme::install(cx) {
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
    }
    settings::load_into_globals(cx);
    cx.bind_keys(menus::key_bindings());
    cx.on_action(|_: &Quit, cx| {
        for handle in cx.windows() {
            let blocked = handle
                .update(cx, |_, window, cx| {
                    gpui_kit::component::WindowExt::has_active_dialog(window, cx)
                })
                .unwrap_or(false);
            if blocked {
                return;
            }
        }
        cx.quit();
    });
    #[cfg(target_os = "macos")]
    {
        cx.on_action(|_: &HideApp, cx| cx.hide());
        cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
    }
    menus::install(cx);
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("{APP_ID} {APP_VERSION}");
            return;
        }
        Some("--help" | "-h") => {
            print!("{}", usage());
            return;
        }
        Some(other) => {
            eprintln!("{APP_ID}: unknown argument `{other}`\n\n{}", usage());
            std::process::exit(2);
        }
        None => {}
    }

    #[cfg(target_os = "linux")]
    linux_session::ensure_wayland_display();
    let log_path = init_logging();
    tracing::info!(
        "{APP_NAME} {APP_VERSION} starting (log: {})",
        log_path.map_or("stderr only".into(), |p| p.display().to_string())
    );

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            init_ui(cx);

            let window_state = cx
                .try_global::<settings::AppSettings>()
                .and_then(|s| s.0.window);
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
            options.app_id = Some(APP_ID.into());
            if let Some(titlebar) = options.titlebar.as_mut() {
                titlebar.title = Some(APP_NAME.into());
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
