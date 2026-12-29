//! Configuration and local storage for Starter App.

pub mod notes_store;
pub mod settings;

use std::path::PathBuf;

pub use notes_store::NotesStore;
pub use settings::{
    Appearance, SYSTEM_UI_FONT, Settings, StoreError, ThemeChoice, UiFont, UpdateSettings,
    WindowState,
};

/// Directory holding Starter App's configuration files.
///
/// `STARTER_APP_CONFIG_DIR` overrides the platform default.
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("STARTER_APP_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("starter-app")
}
