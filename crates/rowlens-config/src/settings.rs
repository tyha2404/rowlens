//! Application settings (`settings.toml`). Every field has a default, so an
//! old or partial file keeps working and unknown keys are ignored.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::StoreError;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    /// Follow the desktop's light / dark preference.
    System,
    Light,
    #[default]
    Dark,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];
}

impl std::fmt::Display for ThemeChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ThemeChoice::System => "System",
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
        })
    }
}

/// How tall the rows of a result grid are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GridDensity {
    #[default]
    Comfortable,
    /// More rows on the screen.
    Compact,
}

impl GridDensity {
    pub const ALL: [GridDensity; 2] = [GridDensity::Comfortable, GridDensity::Compact];

    /// Row height in pixels for a UI font size in pixels.
    pub fn row_height(self, ui_font_size: f32) -> f32 {
        /// Cell text, relative to the UI font size.
        const TEXT: f32 = 0.875;
        /// Tallest letter to lowest descender of the bundled font.
        const LINE: f32 = 1.32;
        /// The line between two rows, and a pixel above and below the text.
        const SPACE: f32 = 3.0;
        match self {
            GridDensity::Comfortable => 32.0,
            GridDensity::Compact => ((ui_font_size * TEXT * LINE).ceil() + SPACE).max(24.0),
        }
    }
}

impl std::fmt::Display for GridDensity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            GridDensity::Comfortable => "Comfortable",
            GridDensity::Compact => "Compact",
        })
    }
}

/// `Appearance::ui_font_family` for the font of the operating system.
pub const SYSTEM_UI_FONT: &str = "system";

/// The font of labels, buttons and menus, as chosen in the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiFont {
    /// The same one as the SQL editor.
    Editor,
    /// The one of the operating system.
    System,
    Named(String),
}

impl UiFont {
    /// Read `Appearance::ui_font_family`. A font that is not in `installed`
    /// is replaced by the editor's: the setting stays, so it works again once
    /// the font is back.
    pub fn resolve(setting: &str, installed: &[String]) -> Self {
        match setting {
            "" => UiFont::Editor,
            SYSTEM_UI_FONT => UiFont::System,
            name if installed.iter().any(|f| f == name) => UiFont::Named(name.to_owned()),
            _ => UiFont::Editor,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeChoice,
    /// Base UI font size in pixels.
    pub ui_font_size: f32,
    /// SQL editor and grid font size in pixels.
    pub editor_font_size: f32,
    /// Font family of SQL and data; empty means the bundled JetBrains Mono NL.
    pub editor_font_family: String,
    /// Font family of labels, buttons and menus: empty for the editor's,
    /// [`SYSTEM_UI_FONT`], or a name. Read it with [`UiFont::resolve`].
    pub ui_font_family: String,
    pub grid_density: GridDensity,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            ui_font_size: 14.0,
            editor_font_size: 13.0,
            editor_font_family: String::new(),
            ui_font_family: String::new(),
            grid_density: GridDensity::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSettings {
    pub line_numbers: bool,
    pub soft_wrap: bool,
    /// Show completions while typing (Ctrl+Space works either way).
    pub auto_complete: bool,
    /// How "Format SQL" writes keywords.
    pub format_keyword_case: FormatKeywordCase,
    /// Spaces per indent level when formatting; 0 = a tab.
    pub format_indent: u8,
    /// Put the comma at the start of a line instead of the end.
    pub format_leading_commas: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FormatKeywordCase {
    #[default]
    Upper,
    Lower,
    /// Keep the case as typed.
    Preserve,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            line_numbers: true,
            soft_wrap: false,
            auto_complete: true,
            format_keyword_case: FormatKeywordCase::Upper,
            format_indent: 4,
            format_leading_commas: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuerySettings {
    /// Rows fetched when a table is opened from the explorer.
    pub open_table_limit: u32,
    /// Ask before UPDATE/DELETE without WHERE, DROP, TRUNCATE...
    pub confirm_dangerous: bool,
    /// Ask before any write on a Production connection.
    pub confirm_production_writes: bool,
    /// New consoles start in manual-transaction mode.
    pub manual_transactions: bool,
    /// Saving an edited row also checks the edited columns still hold the
    /// values that were loaded (optimistic locking).
    pub detect_concurrent_changes: bool,
    /// Open tables as a console (SQL editor above the grid) instead of the
    /// data view.
    pub open_tables_as_console: bool,
    /// Rows a query result keeps in memory; the rest are skipped (use
    /// Export to get every row). `0` = no limit.
    pub max_result_rows: u32,
    /// Warn when a transaction has been open this many minutes (it may be
    /// holding locks). `0` = never.
    pub transaction_warn_minutes: u32,
    /// Count every matching row (`COUNT(*)`) when paging on the server.
    /// Off: the count runs only when asked, since on a large table it scans
    /// the whole table.
    pub auto_count_rows: bool,
}

impl Default for QuerySettings {
    fn default() -> Self {
        Self {
            open_table_limit: 500,
            confirm_dangerous: true,
            confirm_production_writes: true,
            manual_transactions: false,
            detect_concurrent_changes: true,
            open_tables_as_console: false,
            max_result_rows: 100_000,
            transaction_warn_minutes: 5,
            auto_count_rows: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    /// Record executed statements.
    pub enabled: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshSettings {
    /// Trust (and remember) the key of an SSH host seen for the first time.
    /// When off, only hosts already in a known_hosts file are accepted.
    pub trust_new_hosts: bool,
}

impl Default for SshSettings {
    fn default() -> Self {
        Self {
            trust_new_hosts: true,
        }
    }
}

/// Supported AI API providers (stored in `settings.toml`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiProviderChoice {
    #[default]
    Anthropic,
    Google,
    Openai,
    Local,
}

impl AiProviderChoice {
    pub const ALL: [AiProviderChoice; 4] = [
        AiProviderChoice::Anthropic,
        AiProviderChoice::Google,
        AiProviderChoice::Openai,
        AiProviderChoice::Local,
    ];
}

/// AI assistant. Off until the user turns it on; the API key lives in the
/// secret store, never here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    pub enabled: bool,
    pub provider: AiProviderChoice,
    pub model: String,
    /// `low` | `medium` | `high`.
    pub effort: String,
    /// Optional custom base URL (empty uses the provider's default endpoint).
    pub base_url: String,
    /// Allow requests while connected to a Production connection.
    pub allow_production: bool,
    /// Send the schema and the console's current statement as context
    /// (never query results).
    pub send_schema: bool,
    /// Keep the assistant's conversations on disk (`ai_chats.json`).
    pub save_chats: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: AiProviderChoice::Anthropic,
            model: "claude-opus-5-5".into(),
            effort: "medium".into(),
            base_url: String::new(),
            allow_production: false,
            send_schema: true,
            save_chats: true,
        }
    }
}

/// Automatic update checks and self-update preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Automatically check GitHub Releases for a newer version on startup.
    pub auto_check: bool,
    /// Optional version tag skipped by the user (e.g. `"0.3.0"`).
    pub skipped_version: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto_check: true,
            skipped_version: String::new(),
        }
    }
}

/// Main window size, restored on the next start.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub editor: EditorSettings,
    pub query: QuerySettings,
    pub history: HistorySettings,
    pub ssh: SshSettings,
    pub ai: AiSettings,
    pub update: UpdateSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowState>,
    /// Legacy: the explorer no longer narrows its tree to one database. Kept
    /// so an older `settings.toml` still loads and round-trips.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub focus: std::collections::BTreeMap<String, String>,
}

impl Settings {
    pub fn default_path() -> PathBuf {
        crate::config_dir().join("settings.toml")
    }

    /// Load settings; a missing file gives the defaults, a damaged one too
    /// (with the reason, so the app can tell the user). A damaged file is
    /// first copied to `settings.toml.bak`, since the next save replaces it.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        match fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Self>(&text) {
                Ok(settings) => (settings.sanitized(), None),
                Err(e) => {
                    let message = match crate::store::backup_damaged(path) {
                        Some(bak) => format!(
                            "{}: {e} (a copy was kept in {})",
                            path.display(),
                            bak.display()
                        ),
                        None => format!("{}: {e}", path.display()),
                    };
                    tracing::warn!("ignoring {message}");
                    (Self::default(), Some(message))
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Self::default(), None),
            Err(e) => (Self::default(), Some(format!("{}: {e}", path.display()))),
        }
    }

    /// Clamp values to something usable (a hand-edited file may hold anything).
    pub fn sanitized(mut self) -> Self {
        let a = &mut self.appearance;
        a.ui_font_size = clamp_or(a.ui_font_size, 10.0, 24.0, 14.0);
        a.editor_font_size = clamp_or(a.editor_font_size, 8.0, 32.0, 13.0);
        a.editor_font_family = a.editor_font_family.trim().to_owned();
        a.ui_font_family = a.ui_font_family.trim().to_owned();
        self.editor.format_indent = self.editor.format_indent.min(8);
        self.query.open_table_limit = self.query.open_table_limit.clamp(1, 1_000_000);
        if self.query.max_result_rows != 0 {
            self.query.max_result_rows = self.query.max_result_rows.clamp(1_000, 10_000_000);
        }
        self.query.transaction_warn_minutes = self.query.transaction_warn_minutes.min(24 * 60);
        let ai = &mut self.ai;
        ai.model = ai.model.trim().to_owned();
        ai.base_url = ai.base_url.trim().to_owned();
        if ai.model.is_empty() && ai.provider == AiProviderChoice::Anthropic {
            ai.model = AiSettings::default().model;
        }
        if !matches!(
            ai.effort.as_str(),
            "low" | "medium" | "high" | "xhigh" | "max"
        ) {
            ai.effort = AiSettings::default().effort;
        }
        if let Some(w) = &mut self.window {
            w.width = clamp_or(w.width, 640.0, 10_000.0, 1280.0);
            w.height = clamp_or(w.height, 400.0, 10_000.0, 800.0);
        }
        self.update.skipped_version = self.update.skipped_version.trim().to_owned();
        self
    }

    /// Write atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let write_err = |source| StoreError::Write {
            path: path.to_owned(),
            source,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(write_err)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| StoreError::Parse {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text).map_err(write_err)?;
        crate::store::restrict_permissions(&tmp);
        fs::rename(&tmp, path).map_err(write_err)
    }
}

fn clamp_or(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn old_settings_file_gets_format_defaults_and_indent_is_clamped() {
        let (s, _) = {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.toml");
            std::fs::write(&path, "[editor]\nsoft_wrap = true\nformat_indent = 99\n").unwrap();
            Settings::load(&path)
        };
        assert!(s.editor.soft_wrap);
        assert_eq!(s.editor.format_keyword_case, FormatKeywordCase::Upper);
        assert!(!s.editor.format_leading_commas);
        assert_eq!(s.editor.format_indent, 8);
        let lower: Settings = toml::from_str("[editor]\nformat_keyword_case = \"lower\"").unwrap();
        assert_eq!(lower.editor.format_keyword_case, FormatKeywordCase::Lower);
    }

    use super::*;

    #[test]
    fn row_height_follows_density_and_font_size() {
        for size in [10.0, 14.0, 24.0] {
            assert_eq!(GridDensity::Comfortable.row_height(size), 32.0);
        }
        assert_eq!(GridDensity::default().row_height(14.0), 32.0);

        for size in [10.0, 14.0, 18.0] {
            assert_eq!(GridDensity::Compact.row_height(size), 24.0, "{size}");
        }
        // A cell's text is 0.875 of the UI font, and a line of the bundled
        // font 1.32 of that: a taller line makes the row grow.
        for size in [19.0, 20.0, 22.0, 24.0] {
            let line = size * 0.875 * 1.32;
            let row = GridDensity::Compact.row_height(size);
            // One pixel is the line between two rows.
            assert!(row > line + 1.0, "{size}: {line} px of text in {row}");
            assert!(row <= 32.0, "never taller than Comfortable: {row}");
        }
        assert!(GridDensity::Compact.row_height(24.0) > 24.0);
    }

    #[test]
    fn the_ui_font_is_resolved() {
        let installed = ["Arial".to_string(), "System".to_string()];
        let resolve = |setting: &str| UiFont::resolve(setting, &installed);
        assert_eq!(
            resolve(&Appearance::default().ui_font_family),
            UiFont::Editor
        );
        assert_eq!(resolve("system"), UiFont::System);
        assert_eq!(resolve("Arial"), UiFont::Named("Arial".into()));
        // Windows has a font of that name; it is not the "system" setting.
        assert_eq!(resolve("System"), UiFont::Named("System".into()));
        assert_eq!(resolve("Uninstalled Sans"), UiFont::Editor);
        assert_eq!(UiFont::resolve("Arial", &[]), UiFont::Editor);
    }

    #[test]
    fn missing_partial_and_damaged_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        assert_eq!(Settings::load(&path), (Settings::default(), None));

        // A partial file keeps the other defaults; unknown keys are ignored.
        fs::write(
            &path,
            "[appearance]\ntheme = \"dark\"\neditor_font_size = 99\n[future]\nx = 1\n",
        )
        .unwrap();
        let (s, err) = Settings::load(&path);
        assert!(err.is_none());
        assert_eq!(s.appearance.theme, ThemeChoice::Dark);
        assert_eq!(s.appearance.editor_font_size, 32.0); // clamped
        assert_eq!(s.query, QuerySettings::default());

        fs::write(&path, "appearance = 5").unwrap();
        let (s, err) = Settings::load(&path);
        assert_eq!(s, Settings::default());
        assert!(err.unwrap().contains("settings.toml.bak"));
        // The damaged file survives the next save in the backup.
        s.save(&path).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("settings.toml.bak")).unwrap(),
            "appearance = 5"
        );
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let mut s = Settings::default();
        s.appearance.theme = ThemeChoice::Light;
        s.appearance.editor_font_family = "JetBrains Mono".into();
        s.query.open_table_limit = 1000;
        s.editor.soft_wrap = true;
        s.ssh.trust_new_hosts = false;
        s.window = Some(WindowState {
            width: 1400.0,
            height: 900.0,
            maximized: true,
        });
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), (s, None));
    }
}
