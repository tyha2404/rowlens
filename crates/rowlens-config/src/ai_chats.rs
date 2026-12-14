//! Saved AI assistant conversations, kept in `ai_chats.json` (private to the
//! user). Only what the panel shows is stored: questions, answers and the
//! SQL in them, never API keys or row data.
//!
//! A file that cannot be parsed is copied to `ai_chats.json.bak` and
//! reported by [`AiChatStore::load`]; it is never overwritten silently.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::StoreError;
use crate::store::{parse_error, write_atomic};

/// Conversations kept; the least recently updated unpinned ones go first.
pub const MAX_CHATS: usize = 200;
/// Turns kept per conversation (a very long one loses its oldest turns).
pub const MAX_TURNS: usize = 200;

/// One question and its answer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SavedTurn {
    /// Mode label (`Ask`, `Explain`, `Fix`…), as an app-defined key.
    #[serde(default)]
    pub mode: String,
    pub question: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error_text: String,
    /// The user message as sent to the model (kept for follow-ups).
    #[serde(default)]
    pub sent: String,
    #[serde(default)]
    pub answer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    #[serde(default)]
    pub tables_sent: usize,
    #[serde(default)]
    pub tables_total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SavedChat {
    pub id: String,
    pub title: String,
    /// Connection id the chat is about (empty for an unsaved connection).
    #[serde(default)]
    pub connection_id: String,
    /// Database, empty for the connection's default.
    #[serde(default)]
    pub database: String,
    /// Unix milliseconds.
    pub created: i64,
    pub updated: i64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub turns: Vec<SavedTurn>,
}

impl SavedChat {
    /// A title from the first question: one line, at most 60 characters.
    pub fn title_from(question: &str) -> String {
        let line = question.lines().next().unwrap_or("").trim();
        let mut title: String = line.chars().take(60).collect();
        if line.chars().count() > 60 {
            title.push('…');
        }
        if title.is_empty() {
            "New chat".into()
        } else {
            title
        }
    }

    /// Whether `needle` (lowercase) is in the title or any turn.
    pub fn contains(&self, needle: &str) -> bool {
        needle.is_empty()
            || self.title.to_lowercase().contains(needle)
            || self.turns.iter().any(|t| {
                t.question.to_lowercase().contains(needle)
                    || t.answer.to_lowercase().contains(needle)
            })
    }

    /// The conversation as Markdown.
    pub fn to_markdown(&self) -> String {
        let mut out = format!("# {}\n\n", self.title);
        for t in &self.turns {
            out.push_str(&format!("**{}**\n\n", t.question.trim()));
            if !t.error_text.is_empty() {
                out.push_str(&format!("```\n{}\n```\n\n", t.error_text.trim()));
            }
            if let Some(why) = &t.failed {
                out.push_str(&format!("_{why}_\n\n"));
            }
            if !t.answer.is_empty() {
                out.push_str(t.answer.trim());
                out.push_str("\n\n");
            }
        }
        out
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    chats: Vec<SavedChat>,
}

#[derive(Debug, Clone, Default)]
pub struct AiChatStore {
    path: Option<PathBuf>,
    chats: Vec<SavedChat>,
}

impl AiChatStore {
    pub fn default_path() -> PathBuf {
        crate::config_dir().join("ai_chats.json")
    }

    pub fn load_default() -> Result<Self, StoreError> {
        Self::load(Self::default_path())
    }

    pub fn load(path: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let path = path.into();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    path: Some(path),
                    chats: Vec::new(),
                });
            }
            Err(source) => return Err(StoreError::Read { path, source }),
        };
        let file: File = if text.trim().is_empty() {
            File::default()
        } else {
            serde_json::from_str(&text).map_err(|e| parse_error(&path, e))?
        };
        Ok(Self {
            path: Some(path),
            chats: file.chats,
        })
    }

    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Newest first, pinned ones before the rest.
    pub fn list(&self) -> Vec<&SavedChat> {
        let mut out: Vec<&SavedChat> = self.chats.iter().collect();
        out.sort_by_key(|c| (std::cmp::Reverse(c.pinned), std::cmp::Reverse(c.updated)));
        out
    }

    pub fn get(&self, id: &str) -> Option<&SavedChat> {
        self.chats.iter().find(|c| c.id == id)
    }

    pub fn len(&self) -> usize {
        self.chats.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chats.is_empty()
    }

    /// Insert or replace a chat (by id), then drop the oldest unpinned ones
    /// beyond [`MAX_CHATS`].
    pub fn upsert(&mut self, mut chat: SavedChat) {
        if chat.turns.len() > MAX_TURNS {
            let skip = chat.turns.len() - MAX_TURNS;
            chat.turns.drain(..skip);
        }
        match self.chats.iter_mut().find(|c| c.id == chat.id) {
            Some(slot) => *slot = chat,
            None => self.chats.push(chat),
        }
        while self.chats.len() > MAX_CHATS {
            let oldest = self
                .chats
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.pinned)
                .min_by_key(|(_, c)| c.updated)
                .map(|(i, _)| i);
            match oldest {
                Some(i) => {
                    self.chats.remove(i);
                }
                None => break,
            }
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.chats.len();
        self.chats.retain(|c| c.id != id);
        self.chats.len() != before
    }

    pub fn remove_turn(&mut self, id: &str, turn: usize) -> bool {
        match self.chats.iter_mut().find(|c| c.id == id) {
            Some(c) if turn < c.turns.len() => {
                c.turns.remove(turn);
                true
            }
            _ => false,
        }
    }

    pub fn rename(&mut self, id: &str, title: &str) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        if let Some(c) = self.chats.iter_mut().find(|c| c.id == id) {
            c.title = title.to_owned();
        }
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) {
        if let Some(c) = self.chats.iter_mut().find(|c| c.id == id) {
            c.pinned = pinned;
        }
    }

    pub fn clear(&mut self) {
        self.chats.clear();
    }

    /// Write the file atomically; a store without a path does nothing.
    pub fn save(&self) -> Result<(), StoreError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let text = serde_json::to_string(&File {
            chats: self.chats.clone(),
        })
        .map_err(|e| StoreError::Parse {
            path: path.clone(),
            message: e.to_string(),
        })?;
        write_atomic(path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, updated: i64) -> SavedChat {
        SavedChat {
            id: id.into(),
            title: format!("chat {id}"),
            updated,
            created: updated,
            turns: vec![SavedTurn {
                question: "how many orders?".into(),
                answer: "```sql\nSELECT count(*) FROM orders\n```".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn saves_and_loads_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ai_chats.json");
        let mut store = AiChatStore::load(&path).unwrap();
        assert!(store.is_empty());
        store.upsert(chat("a", 1));
        store.upsert(chat("b", 2));
        store.save().unwrap();

        let mut again = AiChatStore::load(&path).unwrap();
        assert_eq!(again.len(), 2);
        assert_eq!(again.list()[0].id, "b");
        assert!(again.remove_turn("a", 0));
        assert!(again.get("a").unwrap().turns.is_empty());
        assert!(again.remove("b"));
        assert!(!again.remove("b"));
        again.clear();
        again.save().unwrap();
        assert!(AiChatStore::load(&path).unwrap().is_empty());
    }

    #[test]
    fn keeps_pinned_and_newest_when_full() {
        let mut store = AiChatStore::in_memory();
        let mut pinned = chat("pinned", 0);
        pinned.pinned = true;
        store.upsert(pinned);
        for i in 1..=MAX_CHATS as i64 + 5 {
            store.upsert(chat(&i.to_string(), i));
        }
        assert_eq!(store.len(), MAX_CHATS);
        assert!(store.get("pinned").is_some());
        assert!(store.get("1").is_none());
        assert!(store.get(&(MAX_CHATS + 5).to_string()).is_some());
    }

    #[test]
    fn damaged_file_is_backed_up_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ai_chats.json");
        fs::write(&path, "{ not json").unwrap();
        assert!(AiChatStore::load(&path).is_err());
        assert!(dir.path().join("ai_chats.json.bak").exists());
    }

    #[test]
    fn titles_search_and_markdown() {
        assert_eq!(SavedChat::title_from("  \n"), "New chat");
        assert!(SavedChat::title_from(&"x".repeat(100)).ends_with('…'));
        let c = chat("a", 1);
        assert!(c.contains("orders"));
        assert!(!c.contains("invoices"));
        assert!(c.to_markdown().contains("# chat a"));
    }
}
