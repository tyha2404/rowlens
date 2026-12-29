use std::fs;

use starter_app_config::NotesStore;
use starter_app_core::notes::{Note, NoteList};

#[test]
fn a_damaged_file_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let store = NotesStore::new(path.clone());

    // Missing file reads as empty.
    let empty = store.load().unwrap();
    assert!(empty.items().is_empty());

    // Write and read back real file.
    let mut list = NoteList::new();
    list.add(Note::new("1", "hello", 100).unwrap());
    store.save(&list).unwrap();
    let loaded = store.load().unwrap();
    assert_eq!(loaded, list);

    // EC10: damaged file is an error and any write is refused until readable again.
    let damaged = "{not valid json";
    fs::write(&path, damaged).unwrap();
    assert!(store.load().is_err());
    assert!(store.save(&list).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
}
