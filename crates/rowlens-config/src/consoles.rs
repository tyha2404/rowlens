//! Console tabs (title + SQL text) restored on the next start.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::StoreError;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConsole {
    pub title: String,
    pub text: String,
    /// Database the console worked in, when not the connection's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// `schema.table` the console was opened for from the explorer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    /// Condition and order typed in a table's data view.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub filter: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub order: String,
    /// `ConnectionConfig::identity` of the connection a data view was opened
    /// on: it reloads by itself only on that connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The console is locked to its database (no database picker).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

/// A tool tab to open again on the next start: which tool, and what it was
/// opened for. Only that is kept, not what was typed in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTool {
    /// Which tool. Text, so that a file of a newer version with an unknown
    /// tool still loads. Empty: the tab is not restored.
    pub kind: String,
    /// Identity of the tab on its connection.
    pub key: String,
    pub title: String,
    /// Position in the tab strip, among consoles and tools.
    pub place: usize,
    /// It was the tab on screen.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shown: bool,
    /// `ConnectionConfig::identity` of its connection (`None`: it needs none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// The table or object it shows, the object's kind, and what tells apart
    /// objects of one name (a routine's signature).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_extra: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
}

impl SavedTool {
    pub fn new(kind: &str, key: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            kind: kind.to_owned(),
            key: key.into(),
            title: title.into(),
            ..Self::default()
        }
    }
}

/// What [`reusable_console`] needs to know about an open console tab.
#[derive(Debug, Clone, Copy)]
pub struct ConsoleInfo<'a> {
    /// Connection (workspace slot) it is bound to.
    pub slot_id: Option<&'a str>,
    /// Database it works in, the default resolved to its name.
    pub database: Option<&'a str>,
    /// A table data view (no SQL editor to put text in).
    pub table_view: bool,
}

/// The console to put SQL meant for `database` on `slot_id` into, instead of
/// opening a new tab: the active one when it fits, otherwise the last one
/// that does. Data views never fit, and neither does a console of another
/// connection or database, so SQL is never run in the wrong place.
pub fn reusable_console(
    consoles: &[ConsoleInfo<'_>],
    active: Option<usize>,
    slot_id: &str,
    database: Option<&str>,
) -> Option<usize> {
    let fits = |c: &ConsoleInfo<'_>| {
        !c.table_view
            && c.slot_id == Some(slot_id)
            && (database.is_none() || c.database == database)
    };
    active
        .filter(|&ix| consoles.get(ix).is_some_and(fits))
        .or_else(|| consoles.iter().rposition(fits))
}

/// Move the tab at `from` to position `to` (past the end: last), and return
/// where the `active` tab is afterwards, so the same tab stays shown.
pub fn move_tab<T>(tabs: &mut Vec<T>, active: usize, from: usize, to: usize) -> usize {
    if from >= tabs.len() {
        return active;
    }
    let to = to.min(tabs.len() - 1);
    let tab = tabs.remove(from);
    tabs.insert(to, tab);
    if active == from {
        to
    } else if from < active && active <= to {
        active - 1
    } else if to <= active && active < from {
        active + 1
    } else {
        active
    }
}

/// The tabs of the strip from left to right, whatever each one shows.
#[derive(Debug, Clone)]
pub struct TabOrder<K>(Vec<K>);

impl<K> Default for TabOrder<K> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: Clone + PartialEq> TabOrder<K> {
    /// A new tab goes last; one that is already open stays where it is.
    pub fn push(&mut self, tab: K) {
        if !self.0.contains(&tab) {
            self.0.push(tab);
        }
    }

    /// Remove a closed tab and return the one to show in its place: the tab
    /// on its left, or on its right when it was the first.
    pub fn remove(&mut self, tab: &K) -> Option<K> {
        let ix = self.position(tab)?;
        self.0.remove(ix);
        self.0.get(ix.saturating_sub(1)).cloned()
    }

    /// Move a tab to position `to` (past the end: last). `false` when it is
    /// not open any more.
    pub fn move_to(&mut self, tab: &K, to: usize) -> bool {
        let Some(from) = self.position(tab) else {
            return false;
        };
        move_tab(&mut self.0, 0, from, to);
        true
    }

    pub fn position(&self, tab: &K) -> Option<usize> {
        self.0.iter().position(|t| t == tab)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, K> {
        self.0.iter()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConsoles {
    #[serde(default)]
    pub active: usize,
    #[serde(default)]
    pub consoles: Vec<SavedConsole>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<SavedTool>,
}

impl SavedConsoles {
    pub fn default_path() -> PathBuf {
        crate::config_dir().join("consoles.toml")
    }

    /// Load saved consoles; a missing or unreadable file yields none (the
    /// app must start even if this file is damaged). A damaged file is first
    /// copied to `consoles.toml.bak`, since the next save replaces it.
    pub fn load(path: &std::path::Path) -> Self {
        Self::try_load(path).unwrap_or_default()
    }

    /// Like [`load`](Self::load), but `None` when the file is missing,
    /// unreadable or damaged, so a caller can tell "the user closed every
    /// console" (`Some` with no consoles) from "nothing was saved".
    pub fn try_load(path: &std::path::Path) -> Option<Self> {
        match fs::read_to_string(path) {
            Ok(text) => match toml::from_str(&text) {
                Ok(saved) => Some(saved),
                Err(e) => {
                    tracing::warn!("ignoring {}: {e}", path.display());
                    crate::store::backup_damaged(path);
                    None
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::warn!("cannot read {}: {e}", path.display());
                None
            }
        }
    }

    /// Write atomically (temp file + rename).
    pub fn save(&self, path: &std::path::Path) -> Result<(), StoreError> {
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

/// SQL left in a console that was closed, kept per connection and database
/// so the next console opened there shows it again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleDrafts {
    #[serde(default)]
    pub drafts: Vec<ConsoleDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleDraft {
    /// `ConnectionConfig::identity` of the connection.
    pub connection: String,
    /// Explicitly chosen database; `None` for the connection's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    pub text: String,
}

impl ConsoleDrafts {
    /// Drafts kept at most; the oldest are dropped first.
    const MAX: usize = 200;

    pub fn default_path() -> PathBuf {
        crate::config_dir().join("console_drafts.toml")
    }

    /// A missing or damaged file is no drafts (a damaged one is backed up).
    pub fn load(path: &std::path::Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!("ignoring {}: {e}", path.display());
                crate::store::backup_damaged(path);
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Remember `text` for the place; blank text forgets the draft.
    pub fn put(&mut self, connection: &str, database: Option<&str>, text: &str) {
        self.drafts
            .retain(|d| !(d.connection == connection && d.database.as_deref() == database));
        if text.trim().is_empty() {
            return;
        }
        self.drafts.push(ConsoleDraft {
            connection: connection.to_owned(),
            database: database.map(str::to_owned),
            text: text.to_owned(),
        });
        let extra = self.drafts.len().saturating_sub(Self::MAX);
        self.drafts.drain(..extra);
    }

    /// Remove and return the draft of the place.
    pub fn take(&mut self, connection: &str, database: Option<&str>) -> Option<String> {
        let ix = self
            .drafts
            .iter()
            .position(|d| d.connection == connection && d.database.as_deref() == database)?;
        Some(self.drafts.remove(ix).text)
    }

    pub fn save(&self, path: &std::path::Path) -> Result<(), StoreError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn info<'a>(slot: &'a str, db: &'a str, table_view: bool) -> ConsoleInfo<'a> {
        ConsoleInfo {
            slot_id: Some(slot),
            database: Some(db),
            table_view,
        }
    }

    #[test]
    fn reuse_prefers_the_active_console() {
        let tabs = [info("a", "x", false), info("a", "x", false)];
        assert_eq!(reusable_console(&tabs, Some(0), "a", Some("x")), Some(0));
        assert_eq!(reusable_console(&tabs, None, "a", Some("x")), Some(1));
    }

    #[test]
    fn reuse_never_crosses_connections_databases_or_data_views() {
        let tabs = [
            info("a", "x", true),
            info("b", "x", false),
            info("a", "y", false),
        ];
        assert_eq!(reusable_console(&tabs, Some(2), "a", Some("x")), None);
        assert_eq!(reusable_console(&tabs, Some(1), "a", Some("y")), Some(2));
        // Any database of the connection fits when none is asked for.
        assert_eq!(reusable_console(&tabs, Some(1), "a", None), Some(2));
    }

    #[test]
    fn pinned_round_trips_and_defaults_to_false() {
        let saved = SavedConsoles {
            active: 0,
            tools: Vec::new(),
            consoles: vec![SavedConsole {
                title: "t".into(),
                pinned: true,
                database: Some("db".into()),
                ..Default::default()
            }],
        };
        let text = toml::to_string_pretty(&saved).unwrap();
        assert_eq!(toml::from_str::<SavedConsoles>(&text).unwrap(), saved);
        let old: SavedConsoles =
            toml::from_str("active = 0\n[[consoles]]\ntitle = \"t\"\ntext = \"\"\n").unwrap();
        assert!(!old.consoles[0].pinned);
    }

    #[test]
    fn files_without_a_connection_still_load() {
        let text = "active = 0\n[[consoles]]\ntitle = \"t\"\ntext = \"\"\ntable = \"main.x\"\n";
        let saved: SavedConsoles = toml::from_str(text).unwrap();
        assert_eq!(saved.consoles[0].connection, None);
    }

    #[test]
    fn try_load_tells_empty_from_missing_or_damaged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("consoles.toml");
        assert_eq!(SavedConsoles::try_load(&path), None);
        SavedConsoles::default().save(&path).unwrap();
        assert_eq!(
            SavedConsoles::try_load(&path),
            Some(SavedConsoles::default())
        );
        fs::write(&path, "consoles = 3").unwrap();
        assert_eq!(SavedConsoles::try_load(&path), None);
    }

    #[test]
    fn moving_a_tab_keeps_the_same_one_active() {
        for from in 0..4 {
            for to in 0..6 {
                for active in 0..4 {
                    let mut tabs = vec!['a', 'b', 'c', 'd'];
                    let (moved, shown) = (tabs[from], tabs[active]);
                    let active = move_tab(&mut tabs, active, from, to);
                    assert_eq!(tabs[to.min(3)], moved);
                    assert_eq!(tabs[active], shown);
                    tabs.retain(|t| *t != moved);
                    assert!(tabs.is_sorted(), "the others keep their order");
                }
            }
        }
        let mut tabs = vec!['a'];
        assert_eq!(move_tab(&mut tabs, 0, 3, 0), 0);
        assert_eq!(tabs, ['a']);
    }

    #[test]
    fn tool_tabs_round_trip_and_unknown_ones_do_not_lose_the_consoles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("consoles.toml");
        let saved = SavedConsoles {
            tools: vec![SavedTool {
                place: 2,
                shown: true,
                connection: Some("conn-1".into()),
                tables: vec!["a".into(), "b".into()],
                ..SavedTool::new("dump", "dump:x\u{1f}y", "Dump x")
            }],
            ..Default::default()
        };
        saved.save(&path).unwrap();
        assert_eq!(SavedConsoles::load(&path), saved);

        // Written by a newer version.
        fs::write(
            &path,
            "[[consoles]]\ntitle = \"c\"\ntext = \"\"\n[[tools]]\nkind = \"later\"\nnew = 1\n",
        )
        .unwrap();
        let loaded = SavedConsoles::load(&path);
        assert_eq!((loaded.consoles.len(), loaded.tools.len()), (1, 1));
        // And one from before tools were saved.
        fs::write(&path, "[[consoles]]\ntitle = \"c\"\ntext = \"\"\n").unwrap();
        assert!(SavedConsoles::load(&path).tools.is_empty());
    }

    #[test]
    fn tab_order_opens_last_moves_and_picks_a_neighbour() {
        let mut order = TabOrder::default();
        for tab in ['a', 'b', 'c', 'b'] {
            order.push(tab);
        }
        let shown = |o: &TabOrder<char>| o.iter().collect::<String>();
        assert_eq!(shown(&order), "abc", "an open tab is not listed twice");
        assert!(order.move_to(&'a', usize::MAX));
        assert_eq!(shown(&order), "bca");
        assert!(!order.move_to(&'x', 0));
        assert_eq!(order.remove(&'c'), Some('b'), "the tab on its left");
        assert_eq!(order.remove(&'b'), Some('a'), "or the one on its right");
        assert_eq!(order.remove(&'x'), None);
        assert_eq!(order.remove(&'a'), None);
        assert_eq!(order.position(&'a'), None);
    }

    #[test]
    fn round_trip_and_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("consoles.toml");
        assert_eq!(SavedConsoles::load(&path), SavedConsoles::default());

        let saved = SavedConsoles {
            active: 1,
            tools: Vec::new(),
            consoles: vec![
                SavedConsole {
                    title: "Console 1".into(),
                    text: "SELECT 1;\n-- \"quoted\" ''' \n".into(),
                    database: Some("analytics".into()),
                    table: Some("public.orders".into()),
                    filter: "total > 10".into(),
                    order: "id DESC".into(),
                    connection: Some("conn-1".into()),
                    pinned: false,
                },
                SavedConsole {
                    title: "Report".into(),
                    text: String::new(),
                    database: None,
                    table: None,
                    filter: String::new(),
                    order: String::new(),
                    connection: None,
                    pinned: false,
                },
            ],
        };
        saved.save(&path).unwrap();
        assert_eq!(SavedConsoles::load(&path), saved);

        fs::write(&path, "consoles = 3").unwrap();
        assert_eq!(SavedConsoles::load(&path), SavedConsoles::default());
        SavedConsoles::default().save(&path).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("consoles.toml.bak")).unwrap(),
            "consoles = 3"
        );
    }

    #[test]
    fn drafts_are_kept_per_place_and_taken_once() {
        let mut d = ConsoleDrafts::default();
        d.put("c1", Some("db"), "select 1");
        d.put("c1", None, "select 2");
        d.put("c1", Some("db"), "select 3"); // replaces
        assert_eq!(d.drafts.len(), 2);
        assert_eq!(d.take("c1", Some("db")).as_deref(), Some("select 3"));
        assert_eq!(d.take("c1", Some("db")), None);
        assert_eq!(d.take("c2", None), None);
        d.put("c1", None, "  \n");
        assert!(d.drafts.is_empty(), "blank text forgets the draft");
    }
}
