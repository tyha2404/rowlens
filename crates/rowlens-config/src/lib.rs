//! Persistent application state: saved connections (TOML file), their
//! passwords (encrypted secrets file), console tabs, query history and settings.

mod ai_chats;
mod bookmarks;
mod consoles;
mod history;
mod secrets;
mod settings;
mod snippets;
mod store;

pub use ai_chats::{AiChatStore, MAX_CHATS, MAX_TURNS, SavedChat, SavedTurn};
pub use bookmarks::{BookmarkStore, QueryBookmark};
pub use consoles::{
    ConsoleDrafts, ConsoleInfo, SavedConsole, SavedConsoles, SavedTool, TabOrder, move_tab,
    reusable_console,
};
pub use history::{CellText, ChangeRecord, History, HistoryEntry, RowChange};
pub use secrets::{FileSecrets, MemorySecrets, SecretStore, shared_secret_store};
pub use settings::{
    AiProviderChoice, AiSettings, Appearance, EditorSettings, FormatKeywordCase, GridDensity,
    HistorySettings, QuerySettings, SYSTEM_UI_FONT, Settings, SshSettings, ThemeChoice, UiFont,
    WindowState,
};
pub use snippets::{Snippet, SnippetStore};
pub use store::{ConnectionStore, StoreError, new_id};

use std::path::PathBuf;

/// Secret-store key of a connection's SSH password or key passphrase (the
/// database password is stored under the connection id itself).
pub fn ssh_secret_key(connection_id: &str) -> String {
    format!("{connection_id}#ssh")
}

/// Directory holding Rowlens's configuration files.
///
/// `ROWLENS_CONFIG_DIR` overrides the platform default
/// (`~/.config/rowlens` on Linux, `~/Library/Application Support/rowlens` on macOS,
/// `%APPDATA%\rowlens` on Windows).
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ROWLENS_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("rowlens");
    // The app was called Tabula up to 0.1.0: move its config over once.
    let legacy = base.join(LEGACY_DIR_NAME);
    if !dir.exists() && legacy.is_dir() && std::fs::rename(&legacy, &dir).is_err() {
        return legacy;
    }
    dir
}

/// Config directory name used before the rename to Rowlens.
const LEGACY_DIR_NAME: &str = "tabula";
