// SPDX-License-Identifier: AGPL-3.0-only
//! Memory core (ADR 0002, #382): today's log, read as it is into folders and notes.
//!
//! Same database, same table, same event kinds, same hash chain. Reading opens the database
//! read-only: no schema migration and no write.

use std::path::Path;

use crate::error::Result;
use crate::state::{Note, State};
use crate::store::Store;

/// A node of the tree (a `space` in the code and the log).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Folder<'a> {
    pub account: &'a str,
    pub name: &'a str,
    /// `None` for a retired folder that the log never described.
    pub created_at: Option<i64>,
    pub label: Option<&'a str>,
    pub parent: Option<&'a str>,
    /// Hidden from listings, not erased.
    pub retired: bool,
}

/// The memory as the log describes it at the time of reading. Versions, statuses, tags, links
/// and pins are carried by each [`Note`].
pub struct Memory {
    events: usize,
    head: String,
    state: State,
}

impl Memory {
    /// Verify the hash chain of the database at `path` and replay its log, both on the same
    /// snapshot. `key` is the passphrase of an encrypted database.
    pub fn read(path: impl AsRef<Path>, key: Option<&str>) -> Result<Self> {
        let events = Store::open_read_only(path, key)?.checked_events()?;
        let state = State::replay(&events)?;
        let head = events.last().map(|event| event.hash.clone()).unwrap_or_default();
        Ok(Memory { events: events.len(), head, state })
    }

    /// Number of events replayed. Kinds this release does not know are not counted.
    pub fn events(&self) -> usize {
        self.events
    }

    /// Hash of the last event replayed, empty for an empty log.
    pub fn head(&self) -> &str {
        &self.head
    }

    /// Every folder, retired ones included, sorted by account and name.
    pub fn folders(&self) -> Vec<Folder<'_>> {
        let retired = &self.state.retired_spaces;
        let mut folders: Vec<Folder<'_>> = self
            .state
            .spaces
            .iter()
            .map(|(key, space)| Folder {
                account: &key.0,
                name: &key.1,
                created_at: Some(space.created_at),
                label: space.label.as_deref(),
                parent: space.parent.as_deref(),
                retired: retired.contains(key),
            })
            .collect();
        for key in retired.iter().filter(|key| !self.state.spaces.contains_key(*key)) {
            folders.push(Folder { account: &key.0, name: &key.1, created_at: None, label: None, parent: None, retired: true });
        }
        folders.sort_by_key(|folder| (folder.account, folder.name));
        folders
    }

    /// Every alias and the folder it names.
    pub fn aliases(&self) -> impl Iterator<Item = (&str, &str)> {
        self.state.aliases.iter().map(|(name, folder)| (name.as_str(), folder.as_str()))
    }

    /// Every note, whatever its status, sorted by account, folder and identifier.
    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.state.notes.values()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::error::Error;
    use crate::event::EventKind;
    use crate::state::NoteStatus;
    use crate::store::NewEvent;

    fn write(path: &Path, events: &[(&str, EventKind, Value)]) {
        let mut store = Store::open(path).unwrap();
        let events = events
            .iter()
            .enumerate()
            .map(|(at, (space, kind, payload))| NewEvent {
                account: "a".into(),
                space: (*space).into(),
                kind: *kind,
                at: at as i64,
                actor: "t".into(),
                payload: payload.clone(),
            })
            .collect();
        store.append_batch(events).unwrap();
    }

    fn sample(path: &Path) {
        use EventKind::*;
        write(path, &[
            ("root", SpaceLabeled, json!({ "label": "Root", "parent": null })),
            ("garden", SpaceLabeled, json!({ "label": "Garden", "parent": "root" })),
            ("attic", SpaceRetired, json!({})),
            ("root", AliasDefined, json!({ "name": "home", "id": "root" })),
            ("garden", NoteCreated, json!({ "note_id": "n1", "title": "Draft", "body": "one" })),
            ("garden", NoteUpdated, json!({ "note_id": "n1", "title": "Final", "body": "two", "tags": ["x"], "pinned": true })),
            ("garden", NoteRetracted, json!({ "note_id": "n1" })),
        ]);
    }

    #[test]
    fn reading_gives_the_folders_and_notes_of_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        sample(&path);

        let memory = Memory::read(&path, None).unwrap();
        assert_eq!(memory.events(), 7);
        let folders: Vec<_> = memory.folders().iter().map(|f| (f.name, f.parent, f.retired)).collect();
        assert_eq!(folders, [("attic", None, true), ("garden", Some("root"), false), ("root", None, false)]);
        assert_eq!(memory.aliases().collect::<Vec<_>>(), [("home", "root")]);
        let note = memory.notes().next().unwrap();
        assert_eq!((note.title.as_str(), note.status, note.pinned), ("Final", NoteStatus::Retracted, true));
        assert_eq!(note.history.first().map(|version| version.body.as_str()), Some("one"));
        let store = Store::open(&path).unwrap();
        assert_eq!(memory.notes().collect::<Vec<_>>(), store.state().unwrap().notes.values().collect::<Vec<_>>());
    }

    #[test]
    fn reading_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        sample(&path);
        let before = std::fs::read(&path).unwrap();

        Memory::read(&path, None).unwrap();
        assert!(before == std::fs::read(&path).unwrap(), "the database file changed");

        let missing = dir.path().join("missing.db");
        assert!(Memory::read(&missing, None).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn a_rewritten_log_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        sample(&path);
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute("UPDATE events SET actor = 'other' WHERE seq = 5", []).unwrap();
        drop(conn);

        assert!(matches!(Memory::read(&path, None), Err(Error::Integrity(5))));
    }
}
