// SPDX-License-Identifier: AGPL-3.0-only
//! Old todo notes become tasks (#437): what is converted, what stays, running it again and the
//! way back.

use std::path::Path;

use arcula_core::{
    CardState, Command, EventKind, Memory, Note, NoteStatus, Store, TodoConversion, TodoUndo, Writer,
};
use serde_json::{json, Value};

const ACCOUNT: &str = "a";

fn opened(dir: &Path) -> Store {
    let mut store = Store::open(dir.join("memory.db")).unwrap();
    let folder = |name: &str| Command::SaveFolder { folder: name.into(), label: None, parent: None };
    Memory::write(&mut store, ACCOUNT, "test", &[folder("garden"), folder("shed")]).unwrap();
    store
}

fn write(store: &mut Store, folder: &str, kind: EventKind, payload: Value) {
    store.append(ACCOUNT, folder, kind, "someone", payload).unwrap();
}

fn note(store: &mut Store, folder: &str, id: &str, tags: &[&str], pinned: bool) {
    let payload = json!({
        "note_id": id, "title": format!("List {id}"), "body": format!("made up {id}"),
        "tags": tags, "pinned": pinned,
    });
    write(store, folder, EventKind::NoteCreated, payload);
}

fn held(store: &mut Store, folder: &str, id: &str) -> Note {
    store.state().unwrap().note(ACCOUNT, folder, id).unwrap().clone()
}

fn kinds_after(store: &Store, from: usize) -> Vec<EventKind> {
    store.verify_chain().unwrap();
    store.events().unwrap()[from..].iter().map(|event| event.kind).collect()
}

fn tasks(store: &Store) -> Vec<arcula_core::Card> {
    store.cards(ACCOUNT, None, 1_000).unwrap()
}

/// One note to convert and one of each kind that stays.
fn mixed(dir: &Path) -> Store {
    let mut store = opened(dir);
    note(&mut store, "garden", "plain", &["todo"], false);
    note(&mut store, "garden", "roadmap", &["todo"], true);
    note(&mut store, "garden", "named", &["todo"], false);
    write(&mut store, "garden", EventKind::AliasDefined, json!({ "name": "work", "id": "named" }));
    note(&mut store, "garden", "rules", &["todo", "instructions"], false);
    note(&mut store, "garden", "other", &["idea"], false);
    note(&mut store, "garden", "gone", &["todo"], false);
    write(&mut store, "garden", EventKind::NoteRetracted, json!({ "note_id": "gone" }));
    note(&mut store, "shed", "closed", &["todo"], false);
    write(&mut store, "shed", EventKind::SpaceRetired, json!({}));
    store
}

const MIXED: TodoConversion = TodoConversion {
    notes: 5,
    kept_pinned: 1,
    kept_aliased: 1,
    kept_rules: 1,
    kept_retired_folder: 1,
    kept_with_task: 0,
    selected: 1,
    shortened: 0,
    converted: 0,
};

#[test]
fn a_check_counts_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = mixed(dir.path());
    let before = store.events().unwrap().len();
    assert_eq!(store.convert_todo_notes(ACCOUNT, false).unwrap(), MIXED);
    assert_eq!(kinds_after(&store, before), []);
    assert!(tasks(&store).is_empty());
}

#[test]
fn each_selected_note_gets_one_task_and_nothing_else_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = mixed(dir.path());
    let before = store.events().unwrap().len();
    let notes_before = store.state().unwrap().notes.clone();

    let report = store.convert_todo_notes(ACCOUNT, true).unwrap();
    assert_eq!(report, TodoConversion { converted: 1, ..MIXED });
    // One event of a kind every release knows: no task event before the account is reconciled.
    assert_eq!(kinds_after(&store, before), [EventKind::NoteRetracted]);

    let tasks = tasks(&store);
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        (tasks[0].space.as_str(), tasks[0].title.as_str(), tasks[0].body.as_str(), tasks[0].state),
        ("garden", "List plain", "made up plain", CardState::Todo)
    );
    let converted = held(&mut store, "garden", "plain");
    assert_eq!(converted.status, NoteStatus::Retracted);
    assert_eq!((converted.body.as_str(), tasks[0].created_at), ("made up plain", converted.created_at));

    let notes_after = store.state().unwrap().notes.clone();
    assert_eq!(notes_after.len(), notes_before.len());
    for (key, note) in notes_before.iter() {
        if key.2 != "plain" {
            assert_eq!(notes_after.get(key), Some(note), "{}", key.2);
        }
    }

    // Run again: nothing is added.
    let before = store.events().unwrap().len();
    let again = store.convert_todo_notes(ACCOUNT, true).unwrap();
    assert_eq!((again.selected, again.converted), (0, 0));
    assert_eq!(kinds_after(&store, before), []);
    assert_eq!(store.cards(ACCOUNT, None, 1_000).unwrap().len(), 1);
}

#[test]
fn a_note_brought_back_by_someone_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    note(&mut store, "garden", "plain", &["todo"], false);
    store.convert_todo_notes(ACCOUNT, true).unwrap();

    let restored = json!({ "note_id": "plain", "title": "List plain", "body": "made up plain", "tags": ["todo"] });
    write(&mut store, "garden", EventKind::NoteUpdated, restored);
    let report = store.convert_todo_notes(ACCOUNT, true).unwrap();
    assert_eq!((report.kept_with_task, report.converted), (1, 0));

    // A newer version of it neither.
    write(&mut store, "garden", EventKind::NoteRetracted, json!({ "note_id": "plain" }));
    let newer = json!({ "note_id": "newer", "title": "List", "body": "again", "tags": ["todo"], "replaces": "plain" });
    write(&mut store, "garden", EventKind::NoteCreated, newer);
    let report = store.convert_todo_notes(ACCOUNT, true).unwrap();
    assert_eq!((report.kept_with_task, report.converted), (1, 0));
    assert_eq!(tasks(&store).len(), 1);
}

#[test]
fn the_way_back_restores_the_notes_and_removes_the_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    note(&mut store, "garden", "plain", &["todo"], false);
    note(&mut store, "shed", "sure", &["todo", "tools"], false);
    write(&mut store, "shed", EventKind::NoteConfirmed, json!({ "note_id": "sure" }));
    let before: Vec<Note> = [held(&mut store, "garden", "plain"), held(&mut store, "shed", "sure")].into();
    assert_eq!(store.convert_todo_notes(ACCOUNT, true).unwrap().converted, 2);

    let report = store.undo_todo_conversion(ACCOUNT).unwrap();
    assert_eq!(report, TodoUndo { restored: 2, left_notes: 0, removed: 2, kept_tasks: 0 });
    assert!(tasks(&store).is_empty());
    for (old, folder) in before.iter().zip(["garden", "shed"]) {
        let now = held(&mut store, folder, &old.id);
        assert_eq!(
            (&now.title, &now.body, &now.tags, now.status, now.pinned),
            (&old.title, &old.body, &old.tags, old.status, old.pinned)
        );
    }
    let events = store.events().unwrap().len();
    assert_eq!(store.undo_todo_conversion(ACCOUNT).unwrap(), TodoUndo::default());
    assert_eq!(kinds_after(&store, events), []);

    // And forward again: one task each.
    assert_eq!(store.convert_todo_notes(ACCOUNT, true).unwrap().converted, 2);
    assert_eq!(tasks(&store).len(), 2);
}

#[test]
fn the_way_back_keeps_a_task_that_was_worked_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    note(&mut store, "garden", "plain", &["todo"], false);
    store.convert_todo_notes(ACCOUNT, true).unwrap();
    let id = tasks(&store)[0].id.clone();
    store.card_move(ACCOUNT, &id, CardState::Done, Writer::Person("someone"), 500).unwrap();

    let report = store.undo_todo_conversion(ACCOUNT).unwrap();
    assert_eq!(report, TodoUndo { restored: 1, left_notes: 0, removed: 0, kept_tasks: 1 });
    assert_eq!(tasks(&store).len(), 1);
    assert_eq!(held(&mut store, "garden", "plain").status, NoteStatus::Active);
    assert_eq!(store.convert_todo_notes(ACCOUNT, true).unwrap().kept_with_task, 1);
}

#[test]
fn an_account_that_keeps_its_tasks_in_the_log_gets_them_there_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    store.reconcile_tasks(ACCOUNT, true).unwrap();
    note(&mut store, "garden", "plain", &["todo"], false);

    let before = store.events().unwrap().len();
    store.convert_todo_notes(ACCOUNT, true).unwrap();
    assert_eq!(kinds_after(&store, before), [EventKind::NoteRetracted, EventKind::TaskSaved]);
    assert_eq!(store.reconcile_tasks(ACCOUNT, false).unwrap().differences, []);

    store.undo_todo_conversion(ACCOUNT).unwrap();
    assert_eq!(store.reconcile_tasks(ACCOUNT, false).unwrap().differences, []);
}

#[test]
fn a_long_note_is_shortened_in_the_task_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let body = "é".repeat(40_000);
    let payload = json!({ "note_id": "long", "title": "", "body": body, "tags": ["todo"] });
    write(&mut store, "garden", EventKind::NoteCreated, payload);

    assert_eq!(store.convert_todo_notes(ACCOUNT, true).unwrap().shortened, 1);
    let task = tasks(&store).remove(0);
    assert!(task.body.len() <= 64 * 1024 && task.body.ends_with('…'));
    assert!(task.title.len() <= 300 && task.title.starts_with('é'));
    assert_eq!(held(&mut store, "garden", "long").body, body);
}
