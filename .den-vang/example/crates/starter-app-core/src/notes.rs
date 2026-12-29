//! Pure note model and list operations.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

pub const MAX_NOTE_CHARS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub text: String,
    pub created_at: u64,
}

impl Note {
    pub fn new(id: impl Into<String>, raw_text: &str, created_at: u64) -> Result<Self> {
        let trimmed = raw_text.trim();
        let len = trimmed.chars().count();
        if len == 0 {
            return Err(Error::Validation("Please enter a note.".into()));
        }
        if len > MAX_NOTE_CHARS {
            return Err(Error::Validation(format!(
                "Notes can be at most {MAX_NOTE_CHARS} characters."
            )));
        }
        Ok(Self {
            id: id.into(),
            text: trimmed.to_owned(),
            created_at,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteList {
    notes: Vec<Note>,
}

impl NoteList {
    pub fn new() -> Self {
        Self { notes: Vec::new() }
    }

    pub fn from_vec(notes: Vec<Note>) -> Self {
        Self { notes }
    }

    pub fn items(&self) -> &[Note] {
        &self.notes
    }

    pub fn add(&mut self, note: Note) {
        self.notes.insert(0, note);
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let Some(pos) = self.notes.iter().position(|n| n.id == id) else {
            return false;
        };
        self.notes.remove(pos);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_NOTE_CHARS, Note, NoteList};

    #[test]
    fn a_note_has_text() {
        assert!(Note::new("1", "", 1).is_err());
        assert!(Note::new("1", "   \n\t ", 1).is_err());

        let exact = "a".repeat(MAX_NOTE_CHARS);
        let ok = Note::new("1", &format!("  {exact}  "), 10).unwrap();
        assert_eq!(ok.text.chars().count(), MAX_NOTE_CHARS);

        let too_long = "a".repeat(MAX_NOTE_CHARS + 1);
        assert!(Note::new("2", &too_long, 20).is_err());

        // Newest note is placed first.
        let mut list = NoteList::new();
        list.add(Note::new("1", "older", 10).unwrap());
        list.add(Note::new("2", "newer", 20).unwrap());
        assert_eq!(
            list.items()
                .iter()
                .map(|n| n.id.as_str())
                .collect::<Vec<_>>(),
            vec!["2", "1"]
        );
        assert!(list.remove("2"));
        assert_eq!(list.items().len(), 1);
        assert!(!list.remove("missing"));
    }
}
