// SPDX-License-Identifier: AGPL-3.0-only
//! Synthetic account for tests and CI: every event kind the current release writes, on made-up
//! data. Times and identifiers are fixed, so two runs describe the same state.

use std::path::Path;

use arcula_core::{EventKind, NewEvent, Store};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{create_private_dir, create_private_file, hex, Result, DATABASE, MARKER};

const ACCOUNT: &str = "synthetic";
const START: i64 = 1_700_000_000;

/// Create a new account folder at `dir` with `notes` notes besides the fixed set of objects.
/// Returns the number of events written.
pub fn generate(dir: &Path, notes: usize, key: Option<&str>) -> Result<usize> {
    use EventKind::*;
    create_private_dir(dir)?;
    create_private_dir(&dir.join("blobs"))?;
    let path = dir.join(DATABASE);
    drop(create_private_file(&path)?);
    let mut store = match key {
        Some(key) => Store::open_with_key(&path, key)?,
        None => Store::open(&path)?,
    };

    let mut log = Log::default();
    log.add("root", SpaceCreated, json!({}));
    log.add("root", SpaceLabeled, json!({ "label": "Root", "parent": null }));
    log.add("garden", SpaceLabeled, json!({ "label": "Garden", "parent": "root" }));
    log.add("attic", SpaceCreated, json!({}));
    log.add("attic", SpaceRetired, json!({}));
    log.add("root", AliasDefined, json!({ "name": "home", "id": "root" }));
    log.add("root", AliasDefined, json!({ "name": "old", "id": "attic" }));
    log.add("root", AliasDefined, json!({ "name": "old", "id": "" }));
    log.add("root", KeyCreated, json!({}));
    log.add("root", KeyRotated, json!({}));
    log.add("root", KeyRevoked, json!({}));

    for index in 0..notes {
        let space = if index % 2 == 0 { "root" } else { "garden" };
        log.add(space, NoteCreated, json!({
            "note_id": format!("note-{index:06}"), "title": format!("Note {index}"),
            "body": format!("Body of note {index}, with accents: é è ç"),
            "tags": ["synthetic"], "links": [], "pinned": index % 7 == 0,
        }));
    }
    log.add("root", NoteCreated, json!({ "note_id": "edited", "title": "Draft", "body": "one" }));
    log.add("root", NoteUpdated, json!({ "note_id": "edited", "title": "Final", "body": "two", "tags": ["a", "b"] }));
    log.add("root", NoteConfirmed, json!({ "note_id": "edited" }));
    log.add("root", NoteCreated, json!({ "note_id": "gone", "title": "Gone", "body": "x" }));
    log.add("root", NoteRetracted, json!({ "note_id": "gone" }));
    log.add("root", NoteCreated, json!({ "note_id": "newer", "title": "Newer", "body": "y", "replaces": "note-000000" }));
    // No identifier of its own: the note takes the one of its event.
    log.add("garden", NoteCreated, json!({ "title": "Unnamed", "body": "z" }));

    let columns = json!([{ "name": "day", "kind": "date", "required": true }, { "name": "count", "kind": "integer" }]);
    let row = |id: &str, count: i64| json!({ "id": id, "values": { "day": "2026-01-01", "count": count }, "at": START, "source": "mcp", "origin": ["app", id] });
    log.add("garden", BaseCreated, json!({ "id": "table-1", "name": "Harvest", "columns": columns }));
    log.add("garden", RowsAdded, json!({ "base": "table-1", "rows": [row("r1", 1), row("r2", 2), row("r3", 3)] }));
    log.add("garden", RowSuperseded, json!({ "base": "table-1", "row": "r1", "reason": "typo", "new": row("r4", 4) }));
    log.add("garden", RowRetired, json!({ "base": "table-1", "row": "r2", "reason": "done" }));
    log.add("root", BaseImported, json!({ "id": "table-2", "name": "Imported", "columns": [{ "name": "word" }], "rows": [["a"], ["b"]], "created_at": START }));
    log.add("root", BaseCreated, json!({ "id": "table-3", "name": "Dropped", "columns": columns }));
    log.add("root", BaseDropped, json!({ "base": "table-3", "reason": "unused" }));
    // A later import retires the rows it no longer holds, a row sent again changes nothing, and
    // a table moved to another folder keeps its rows.
    log.add("root", BaseImported, json!({ "id": "table-2", "name": "Imported", "columns": [{ "name": "word" }], "rows": [["b"], ["c"]], "created_at": START }));
    log.add("garden", RowsAdded, json!({ "base": "table-1", "rows": [row("r3", 30)] }));
    log.add("garden", BaseCreated, json!({ "id": "table-2", "name": "Imported", "columns": [{ "name": "word" }], "moved_from": "root" }));
    log.add("root", DashboardImported, json!({ "id": "board-1", "title": "Board", "definition": { "cards": [] } }));

    let preview = blob(dir, b"synthetic preview")?;
    let first = blob(dir, b"first version of a synthetic file")?;
    let second = blob(dir, b"second version of a synthetic file")?;
    log.add("garden", FileStored, json!({ "id": "file-1", "name": "plan.txt", "mime": "text/plain", "size": 33, "sha256": first, "preview": preview }));
    log.add("garden", FileStored, json!({ "id": "file-2", "name": "plan.txt", "mime": "text/plain", "size": 34, "sha256": second, "replaces": "file-1", "note": "edited" }));
    log.add("garden", FileRetired, json!({ "id": "file-2", "reason": "old plan" }));

    let count = log.events.len();
    store.append_batch(log.events)?;
    drop(store);
    drop(create_private_file(&dir.join(MARKER))?);
    Ok(count)
}

#[derive(Default)]
struct Log {
    events: Vec<NewEvent>,
}

impl Log {
    fn add(&mut self, space: &str, kind: EventKind, payload: Value) {
        self.events.push(NewEvent {
            account: ACCOUNT.into(),
            space: space.into(),
            kind,
            at: START + self.events.len() as i64,
            actor: "generator".into(),
            payload,
        });
    }
}

fn blob(dir: &Path, bytes: &[u8]) -> Result<String> {
    use std::io::Write;
    let sha = hex(&Sha256::digest(bytes));
    let folder = dir.join("blobs").join(&sha[..2]);
    if !folder.is_dir() {
        create_private_dir(&folder)?;
    }
    create_private_file(&folder.join(&sha))?.write_all(bytes)?;
    Ok(sha)
}
