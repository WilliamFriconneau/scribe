// SPDX-License-Identifier: AGPL-3.0-only
//! Memory core (ADR 0002, #382 to #384): today's log, read as it is into folders, notes, data
//! tables and files, and written back through [`Command`]s.
//!
//! Same database, same table, same event kinds, same hash chain. Reading opens the database
//! read-only: no schema migration and no write.

pub mod values;
mod write;

pub use write::{Command, NewFile, NewRow, NoteEdit, NoteText, Receipt, Refusal, TaskBy};

use std::fs::File;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::event::hex;
use crate::state::{Base, FileRecord, Note, State};
use crate::store::Store;
use crate::tasks::Task;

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

    /// Every data table (a `base` in the code and the log), dropped ones included, sorted by
    /// account, folder and identifier. A [`Base`] carries its columns, its active rows in order
    /// and, in `row_log`, every row ever written, superseded and retired ones included.
    pub fn tables(&self) -> impl Iterator<Item = &Base> {
        self.state.bases.values()
    }

    /// Every task, retired ones included, sorted by account and identifier. Empty until the tasks
    /// of the account are kept in the log.
    pub fn tasks(&self) -> impl Iterator<Item = &Task> {
        self.state.tasks.values()
    }

    /// Every file, whatever its status, sorted by account, folder and identifier. The record is
    /// in the log and the content on disk: see [`file_content`].
    pub fn files(&self) -> impl Iterator<Item = &FileRecord> {
        self.state.files.values()
    }
}

/// What the `blobs` folder of an account holds under the SHA-256 of a file or of its preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// The stored bytes have this SHA-256.
    Intact,
    /// Nothing is stored, or this is not a SHA-256. The server frees the content of old replaced
    /// versions.
    Missing,
    /// The stored bytes have another SHA-256.
    Altered,
}

/// Hash the content stored in `blobs` under `sha256`.
pub fn file_content(blobs: &Path, sha256: &str) -> Result<Content> {
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(Content::Missing);
    }
    let mut file = match File::open(blobs.join(&sha256[..2]).join(sha256)) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Content::Missing),
        Err(error) => return Err(error.into()),
    };
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(if hex(&hasher.finalize()) == sha256 { Content::Intact } else { Content::Altered })
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::error::Error;
    use crate::event::EventKind;
    use crate::state::{FileStatus, RowStatus};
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
    fn reading_gives_the_tables_with_every_row_ever_written() {
        use EventKind::*;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        let row = |id: &str, n: i64| json!({ "id": id, "values": { "n": n } });
        let columns = json!([{ "name": "n", "kind": "integer" }]);
        write(&path, &[
            ("garden", BaseCreated, json!({ "id": "t1", "name": "Harvest", "columns": columns })),
            ("garden", RowsAdded, json!({ "base": "t1", "rows": [row("r1", 1), row("r2", 2)] })),
            // The same row sent again changes nothing.
            ("garden", RowsAdded, json!({ "base": "t1", "rows": [row("r1", 9)] })),
            ("garden", RowSuperseded, json!({ "base": "t1", "row": "r1", "reason": "typo", "new": row("r3", 3) })),
            ("garden", RowRetired, json!({ "base": "t1", "row": "r2", "reason": "done" })),
            // A retired row stays retired.
            ("garden", RowSuperseded, json!({ "base": "t1", "row": "r2", "new": row("r4", 4) })),
            ("garden", BaseCreated, json!({ "id": "t2", "name": "Old", "columns": columns })),
            ("garden", BaseDropped, json!({ "base": "t2", "reason": "unused" })),
        ]);

        let memory = Memory::read(&path, None).unwrap();
        let tables: Vec<_> = memory.tables().collect();
        assert_eq!(tables.iter().map(|t| (t.name.as_str(), t.dropped.as_deref())).collect::<Vec<_>>(), [("Harvest", None), ("Old", Some("unused"))]);
        assert_eq!(tables[0].columns[0].name, "n");
        assert_eq!(tables[0].rows, [["3"]]);
        let rows: Vec<_> = tables[0].row_log.iter().map(|r| (r.id.as_str(), r.status)).collect();
        assert_eq!(rows, [("r1", RowStatus::Superseded), ("r2", RowStatus::Retired), ("r3", RowStatus::Active)]);
    }

    #[test]
    fn reading_gives_the_files_and_the_state_of_their_content() {
        use EventKind::*;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        let blobs = dir.path().join("blobs");
        let [kept, changed, gone] = ["kept", "changed", "gone"].map(|text| hex(&Sha256::digest(text)));
        for (sha, bytes) in [(&kept, "kept"), (&changed, "something else")] {
            std::fs::create_dir_all(blobs.join(&sha[..2])).unwrap();
            std::fs::write(blobs.join(&sha[..2]).join(sha), bytes).unwrap();
        }
        write(&path, &[
            ("garden", FileStored, json!({ "id": "f1", "name": "plan", "sha256": gone })),
            ("garden", FileStored, json!({ "id": "f2", "name": "plan", "sha256": kept, "replaces": "f1" })),
            ("garden", FileStored, json!({ "id": "f3", "name": "map", "sha256": changed })),
            ("garden", FileRetired, json!({ "id": "f3", "reason": "old" })),
        ]);

        let memory = Memory::read(&path, None).unwrap();
        let files: Vec<_> = memory.files().map(|f| (f.id.as_str(), f.status, file_content(&blobs, &f.sha256).unwrap())).collect();
        assert_eq!(files, [
            ("f1", FileStatus::Superseded, Content::Missing),
            ("f2", FileStatus::Active, Content::Intact),
            ("f3", FileStatus::Retired, Content::Altered),
        ]);
        assert_eq!(file_content(&blobs, "../../etc").unwrap(), Content::Missing);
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
