// SPDX-License-Identifier: AGPL-3.0-only
use std::path::Path;

use arcula_core::{EventKind, NewEvent, Store};
use scribe_verify::{compare, copy_account, export_copy, export_copy_memory, memory_part, read_export, rehearse, synthetic, write_export, Difference, DATABASE};
use serde_json::json;

fn exported(dir: &Path, key: Option<&str>) -> Vec<scribe_verify::Object> {
    export_copy(dir, key).unwrap()
}

#[test]
fn a_copy_exports_like_its_source_and_twice_alike() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("account");
    let copy = tmp.path().join("copy");
    synthetic::generate(&source, 20, None).unwrap();
    let before = std::fs::read(source.join(DATABASE)).unwrap();

    let summary = copy_account(&source.join(DATABASE), &copy, None).unwrap();
    assert_eq!(summary.blobs, 3);
    assert_eq!(std::fs::read(source.join(DATABASE)).unwrap(), before, "the source was written");

    let first = exported(&copy, None);
    assert_eq!(compare(&first, &exported(&copy, None)), []);
    assert_eq!(compare(&first, &exported(&source, None)), []);
    for kind in ["log", "space", "alias", "note", "note_version", "base", "row", "dashboard", "file"] {
        assert!(first.iter().any(|object| object.kind == kind), "no {kind} in the export");
    }
    assert!(!first.iter().any(|object| object.fields.values().any(|value| value.len() != 64)));

    let file = tmp.path().join("export.jsonl");
    write_export(&file, &first).unwrap();
    assert_eq!(compare(&first, &read_export(&file).unwrap()), []);
    assert!(write_export(&file, &first).is_err(), "an export is never overwritten");
}

#[test]
fn the_memory_core_reads_like_the_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("account");
    synthetic::generate(&source, 20, None).unwrap();

    let current = memory_part(&exported(&source, None));
    let memory = export_copy_memory(&source, None).unwrap();
    assert_eq!(compare(&current, &memory), []);
    for kind in ["log", "space", "alias", "note", "note_version", "base", "row", "file"] {
        assert!(memory.iter().any(|object| object.kind == kind), "no {kind} read by the memory core");
    }
    assert!(export_copy_memory(tmp.path(), None).is_err(), "a folder without the mark is refused");
}

#[test]
fn an_altered_note_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("account");
    synthetic::generate(&source, 5, None).unwrap();
    let copy = tmp.path().join("copy");
    copy_account(&source.join(DATABASE), &copy, None).unwrap();
    let before = exported(&copy, None);

    // One more write on a single note, through the log.
    let mut store = Store::open(copy.join(DATABASE)).unwrap();
    store
        .append_batch(vec![NewEvent {
            account: "synthetic".into(),
            space: "root".into(),
            kind: EventKind::NoteUpdated,
            at: 1_800_000_000,
            actor: "test".into(),
            payload: json!({ "note_id": "edited", "title": "Final", "body": "altered", "tags": ["a", "b"] }),
        }])
        .unwrap();
    drop(store);

    let differences = compare(&before, &exported(&copy, None));
    let note = differences.iter().find_map(|difference| match difference {
        Difference::Different { kind, key, fields } if kind == "note" => Some((key.clone(), fields.clone())),
        _ => None,
    });
    let (key, fields) = note.expect("the altered note is reported");
    assert_eq!(key, ["synthetic", "root", "edited"]);
    assert!(fields.contains(&"body".to_string()), "{fields:?}");
}

#[test]
fn a_rewritten_event_breaks_the_chain() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("account");
    synthetic::generate(&source, 5, None).unwrap();
    let connection = rusqlite::Connection::open(source.join(DATABASE)).unwrap();
    let changed = connection
        .execute("UPDATE events SET payload = replace(payload, 'Final', 'Forged') WHERE payload LIKE '%Final%'", [])
        .unwrap();
    assert_eq!(changed, 1);
    drop(connection);
    assert!(export_copy(&source, None).is_err());
}

#[test]
fn a_missing_or_changed_content_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("account");
    synthetic::generate(&source, 1, None).unwrap();
    let before = exported(&source, None);
    let mut blobs = Vec::new();
    for folder in std::fs::read_dir(source.join("blobs")).unwrap() {
        for file in std::fs::read_dir(folder.unwrap().path()).unwrap() {
            blobs.push(file.unwrap().path());
        }
    }
    blobs.sort();
    std::fs::remove_file(&blobs[0]).unwrap();
    std::fs::write(&blobs[1], b"changed").unwrap();
    let differences = compare(&before, &exported(&source, None));
    assert!(!differences.is_empty());
    assert!(differences.iter().all(|difference| matches!(difference, Difference::Different { kind, .. } if kind == "file")));
    assert_eq!(compare(&memory_part(&exported(&source, None)), &export_copy_memory(&source, None).unwrap()), []);
}

#[test]
fn an_encrypted_account_is_copied_with_its_key() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("account");
    synthetic::generate(&source, 5, Some("synthetic passphrase")).unwrap();
    assert!(Store::is_encrypted(source.join(DATABASE)));
    let copy = tmp.path().join("copy");
    copy_account(&source.join(DATABASE), &copy, Some("synthetic passphrase")).unwrap();
    assert!(Store::is_encrypted(copy.join(DATABASE)));
    assert_eq!(compare(&exported(&source, Some("synthetic passphrase")), &exported(&copy, Some("synthetic passphrase"))), []);
}

#[test]
fn a_folder_that_is_not_a_copy_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    Store::open(tmp.path().join(DATABASE)).unwrap();
    assert!(export_copy(tmp.path(), None).is_err());
}

#[test]
fn a_copy_is_never_made_inside_the_source() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("account");
    synthetic::generate(&source, 1, None).unwrap();
    assert!(copy_account(&source.join(DATABASE), &source.join("copy"), None).is_err());
    assert!(!source.join("copy").exists());
}

#[test]
fn every_write_of_the_memory_core_reads_like_the_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("account");
    synthetic::generate(&source, 5, None).unwrap();
    let before = exported(&source, None);

    let done = rehearse(&source, None).unwrap();
    assert!(done.after > done.before);
    for kind in [
        "space_labeled", "space_retired", "alias_defined", "note_created", "note_updated", "note_retracted",
        "note_confirmed", "base_created", "rows_added", "row_superseded", "row_retired", "base_dropped",
        "file_stored", "file_retired",
    ] {
        assert!(done.kinds.contains_key(kind), "{kind} was not written: {:?}", done.kinds);
    }
    #[cfg(feature = "bots")]
    for kind in ["message_posted", "run_changed", "approval_decided"] {
        assert!(done.kinds.contains_key(kind), "{kind} was not written: {:?}", done.kinds);
    }
    let after = exported(&source, None);
    assert_eq!(compare(&memory_part(&after), &export_copy_memory(&source, None).unwrap()), []);
    // What was there before is untouched.
    assert!(!compare(&before, &after)
        .iter()
        .any(|difference| matches!(difference, Difference::Missing { .. })
            || matches!(difference, Difference::Different { kind, .. } if kind != "log" && kind != "space")));
    assert!(rehearse(tmp.path(), None).is_err(), "a folder without the mark is refused");
}
