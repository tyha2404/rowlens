//! Persistent JSON store for `notes.json`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use starter_app_core::notes::{Note, NoteList};

use crate::StoreError;

#[derive(Debug, Serialize, Deserialize)]
struct NotesFile {
    version: u32,
    notes: Vec<Note>,
}

pub struct NotesStore {
    path: PathBuf,
}

impl NotesStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn default_path() -> PathBuf {
        crate::config_dir().join("notes.json")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<NoteList, StoreError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(NoteList::new()),
            Err(source) => {
                return Err(StoreError::Write {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        let parsed: NotesFile = serde_json::from_str(&text).map_err(|e| StoreError::Parse {
            path: self.path.clone(),
            message: e.to_string(),
        })?;
        if parsed.version != 1 {
            return Err(StoreError::Parse {
                path: self.path.clone(),
                message: format!("unsupported notes version {}", parsed.version),
            });
        }
        Ok(NoteList::from_vec(parsed.notes))
    }

    pub fn save(&self, list: &NoteList) -> Result<(), StoreError> {
        // EC10: never overwrite an existing damaged file.
        if self.path.exists() {
            self.load()?;
        }
        let write_err = |source| StoreError::Write {
            path: self.path.clone(),
            source,
        };
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(write_err)?;
        }
        let payload = NotesFile {
            version: 1,
            notes: list.items().to_vec(),
        };
        let text = serde_json::to_string_pretty(&payload).map_err(|e| StoreError::Parse {
            path: self.path.clone(),
            message: e.to_string(),
        })?;
        let tmp = self.path.with_extension("json.tmp");
        if let Err(e) = fs::write(&tmp, text) {
            let _ = fs::remove_file(&tmp);
            return Err(write_err(e));
        }
        if let Err(e) = fs::rename(&tmp, &self.path) {
            let _ = fs::remove_file(&tmp);
            return Err(write_err(e));
        }
        Ok(())
    }
}
