// SPDX-License-Identifier: AGPL-3.0-only
use std::path::Path;

use serde_json::{json, Value};

use super::*;
use crate::state::FileRecord;

const ACCOUNT: &str = "a";

fn run(store: &mut Store, commands: &[Command]) -> Result<Vec<Receipt>> {
    Memory::write(store, ACCOUNT, "test", commands)
}

/// One command, the identifier it wrote.
fn one(store: &mut Store, command: Command) -> String {
    run(store, &[command]).unwrap().remove(0).ids.remove(0)
}

fn refusal(store: &mut Store, command: Command) -> Refusal {
    match run(store, &[command]) {
        Err(Error::Refused(refusal)) => refusal,
        other => panic!("not refused: {other:?}"),
    }
}

fn folder(name: &str, parent: Option<&str>) -> Command {
    Command::SaveFolder { folder: name.into(), label: Some(name.to_uppercase()), parent: parent.map(str::to_string) }
}

fn note(folder: &str, id: &str, title: &str) -> Command {
    Command::CreateNote {
        folder: folder.into(),
        id: Some(id.into()),
        text: NoteText { title: title.into(), body: format!("{title} body"), ..Default::default() },
    }
}

fn pin(folder: &str, id: &str, pinned: bool) -> Command {
    Command::EditNote { folder: folder.into(), note: id.into(), edit: NoteEdit { pinned: Some(pinned), ..Default::default() } }
}

fn opened(dir: &Path) -> Store {
    let mut store = Store::open(dir.join("memory.db")).unwrap();
    run(&mut store, &[folder("root", None), folder("garden", Some("root"))]).unwrap();
    store
}

fn events(store: &Store) -> usize {
    store.verify_chain().unwrap()
}

/// The shared state must be the replay of what is on disk.
fn check(store: &Store, dir: &Path) -> Memory {
    let memory = Memory::read(dir.join("memory.db"), None).unwrap();
    let state = store.state().unwrap();
    assert_eq!(memory.events(), events(store));
    assert_eq!(memory.notes().collect::<Vec<_>>(), state.notes.values().collect::<Vec<_>>());
    assert_eq!(memory.files().collect::<Vec<_>>(), state.files.values().collect::<Vec<&FileRecord>>());
    assert_eq!(
        memory.tables().map(|table| (&table.id, &table.rows, table.is_dropped())).collect::<Vec<_>>(),
        state.bases.values().map(|table| (&table.id, &table.rows, table.is_dropped())).collect::<Vec<_>>()
    );
    memory
}

#[test]
fn folders_are_created_moved_named_and_retired() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let before = events(&store);
    assert_eq!(run(&mut store, &[folder("garden", Some("root"))]).unwrap()[0].events, 0, "nothing to change");
    assert_eq!(events(&store), before);
    assert_eq!(refusal(&mut store, folder("Bad Name", None)), Refusal::FolderName);
    assert_eq!(refusal(&mut store, folder("shed", Some("nowhere"))), Refusal::UnknownFolder("nowhere".into()));
    assert_eq!(refusal(&mut store, folder("root", Some("garden"))), Refusal::FolderCycle);
    assert_eq!(refusal(&mut store, folder("root", Some("root"))), Refusal::FolderCycle);

    one(&mut store, note("garden", "n1", "Seeds"));
    assert_eq!(
        refusal(&mut store, Command::RetireFolder { folder: "root".into() }),
        Refusal::FolderNotEmpty { notes: 0, tables: 0, folders: 1, tasks: 0 }
    );
    assert_eq!(
        refusal(&mut store, Command::RetireFolder { folder: "garden".into() }),
        Refusal::FolderNotEmpty { notes: 1, tables: 0, folders: 0, tasks: 0 }
    );

    one(&mut store, Command::SetAlias { alias: "Seeds".into(), note: Some("n1".into()) });
    assert_eq!(refusal(&mut store, Command::SetAlias { alias: "x".into(), note: Some("n1".into()) }), Refusal::AliasName);
    assert_eq!(
        refusal(&mut store, Command::SetAlias { alias: "lost".into(), note: Some("n9".into()) }),
        Refusal::UnknownNote("n9".into())
    );
    one(&mut store, Command::SetAlias { alias: "seeds".into(), note: None });
    assert_eq!(refusal(&mut store, Command::SetAlias { alias: "seeds".into(), note: None }), Refusal::UnknownAlias("seeds".into()));

    run(&mut store, &[
        Command::RetractNote { folder: "garden".into(), note: "n1".into() },
        Command::RetireFolder { folder: "garden".into() },
    ])
    .unwrap();
    assert_eq!(refusal(&mut store, note("garden", "n2", "Late")), Refusal::RetiredFolder("garden".into()));
    one(&mut store, folder("garden", Some("root")));
    one(&mut store, note("garden", "n2", "Back"));
    check(&store, dir.path());
}

#[test]
fn a_folder_with_unfinished_tasks_stays() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let card = crate::cards::NewCard { space: "garden", title: "Water", ..Default::default() };
    store.card_add(ACCOUNT, &card, "test", 1).unwrap();
    assert_eq!(
        refusal(&mut store, Command::RetireFolder { folder: "garden".into() }),
        Refusal::FolderNotEmpty { notes: 0, tables: 0, folders: 0, tasks: 1 }
    );
}

#[test]
fn a_note_keeps_one_live_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    one(&mut store, note("garden", "n1", "Draft"));
    assert_eq!(refusal(&mut store, note("garden", "n1", "Again")), Refusal::IdTaken("n1".into()));
    one(&mut store, pin("garden", "n1", true));

    let replace = |note: &str, id: &str| Command::ReplaceNote {
        folder: "garden".into(),
        note: note.into(),
        id: Some(id.into()),
        title: "Final".into(),
        body: "two".into(),
        tags: None,
        source: None,
    };
    let receipt = run(&mut store, &[replace("n1", "n2")]).unwrap().remove(0);
    assert_eq!((receipt.ids, receipt.events), (vec!["n2".to_string()], 2), "the new version and the unpinned old one");
    let state = store.state().unwrap();
    let (old, new) = (state.note(ACCOUNT, "garden", "n1").unwrap(), state.note(ACCOUNT, "garden", "n2").unwrap());
    assert_eq!((old.status, old.pinned, new.pinned), (NoteStatus::Replaced, false, true));

    assert_eq!(refusal(&mut store, replace("n1", "n3")), Refusal::NoteReplaced("n1".into()));
    assert_eq!(refusal(&mut store, pin("garden", "n1", true)), Refusal::NoteReplaced("n1".into()));
    assert_eq!(
        refusal(&mut store, Command::ConfirmNote { folder: "garden".into(), note: "n2".into() }),
        Refusal::NotStateNote("n2".into())
    );

    let retract = |note: &str| Command::RetractNote { folder: "garden".into(), note: note.into() };
    let restore = |note: &str| Command::RestoreNote { folder: "garden".into(), note: note.into() };
    one(&mut store, retract("n2"));
    assert_eq!(run(&mut store, &[retract("n2")]).unwrap()[0].events, 0, "already retired");
    assert_eq!(refusal(&mut store, pin("garden", "n2", false)), Refusal::NoteNotActive("n2".into()));
    one(&mut store, restore("n2"));
    assert_eq!(refusal(&mut store, restore("n2")), Refusal::NoteNotRetracted("n2".into()));
    // The old version stays replaced when its successor is retired.
    one(&mut store, retract("n2"));
    assert_eq!(refusal(&mut store, replace("n1", "n3")), Refusal::NoteNotActive("n1".into()));
    // A second live version of n1, as older logs may hold, makes the first one unrestorable.
    let payload = json!({ "note_id": "n3", "title": "Other", "replaces": "n1" });
    store.append(ACCOUNT, "garden", crate::event::EventKind::NoteCreated, "test", payload).unwrap();
    assert_eq!(refusal(&mut store, restore("n2")), Refusal::NoteReplaced("n2".into()));

    one(&mut store, Command::CreateNote {
        folder: "garden".into(),
        id: Some("s1".into()),
        text: NoteText { title: "Open".into(), tags: vec!["etat".into()], ..Default::default() },
    });
    one(&mut store, Command::ConfirmNote { folder: "garden".into(), note: "s1".into() });
    check(&store, dir.path());
}

#[test]
fn a_moved_note_keeps_its_identifier_and_versions() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    one(&mut store, note("garden", "n1", "Draft"));
    one(&mut store, Command::EditNote {
        folder: "garden".into(),
        note: "n1".into(),
        edit: NoteEdit { title: Some("Final".into()), ..Default::default() },
    });
    let move_to = |to: &str| Command::MoveNote { folder: "garden".into(), note: "n1".into(), to: to.into() };
    assert_eq!(run(&mut store, &[move_to("garden")]).unwrap()[0].events, 0);
    assert_eq!(refusal(&mut store, move_to("nowhere")), Refusal::UnknownFolder("nowhere".into()));
    one(&mut store, move_to("root"));
    let state = store.state().unwrap();
    assert_eq!(state.note(ACCOUNT, "garden", "n1").unwrap().status, NoteStatus::Retracted);
    let moved = state.note(ACCOUNT, "root", "n1").unwrap();
    assert_eq!((moved.title.as_str(), moved.status, moved.history.len()), ("Final", NoteStatus::Active, 1));
    assert_eq!(moved.history[0].title, "Draft");
    assert_eq!(refusal(&mut store, move_to("root")), Refusal::NoteNotActive("n1".into()));
    check(&store, dir.path());
}

#[test]
fn a_retired_or_replaced_note_cannot_be_moved() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    one(&mut store, note("garden", "n1", "Retired"));
    one(&mut store, Command::RetractNote { folder: "garden".into(), note: "n1".into() });
    let move_to = |id: &str, to: &str| Command::MoveNote { folder: "garden".into(), note: id.into(), to: to.into() };
    assert_eq!(refusal(&mut store, move_to("n1", "root")), Refusal::NoteNotActive("n1".into()));

    one(&mut store, note("garden", "n2", "First"));
    one(&mut store, Command::ReplaceNote {
        folder: "garden".into(),
        note: "n2".into(),
        id: Some("n3".into()),
        title: "Second".into(),
        body: "Second body".into(),
        tags: None,
        source: None,
    });
    assert_eq!(refusal(&mut store, move_to("n2", "root")), Refusal::NoteReplaced("n2".into()));
    let state = store.state().unwrap();
    assert!(state.note(ACCOUNT, "garden", "n2").is_some());
    assert!(state.note(ACCOUNT, "root", "n2").is_none());
    check(&store, dir.path());
}

#[test]
fn tables_and_rows_are_written_once_and_never_erased() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let columns = vec![BaseColumn { name: "count".into(), kind: "integer".into(), required: true }];
    let create = |name: &str| Command::CreateTable { folder: "garden".into(), name: name.into(), columns: columns.clone() };
    let table = one(&mut store, create("Harvest"));
    assert_eq!(refusal(&mut store, create("harvest")), Refusal::TableExists);

    let row = |count: Value, origin: Option<&str>| NewRow {
        values: json!({ "count": count }).as_object().unwrap().clone(),
        origin: origin.map(|id| ("app".to_string(), id.to_string())),
        author: "test".into(),
        source: "mcp".into(),
        ..Default::default()
    };
    let add = |rows: Vec<NewRow>| Command::AddRows { table: table.clone(), rows };
    let ids = run(&mut store, &[add(vec![row(json!(1), Some("r1")), row(json!(2), None), row(json!(9), Some("r1"))])])
        .unwrap()
        .remove(0)
        .ids;
    assert_eq!(ids[0], ids[2], "the same origin is the same row");
    let replayed = run(&mut store, &[add(vec![row(json!(5), Some("r1"))])]).unwrap().remove(0);
    assert_eq!((replayed.ids, replayed.events), (vec![ids[0].clone()], 0));
    let before = events(&store);
    assert!(matches!(refusal(&mut store, add(vec![row(json!(3), None), row(json!("three"), None)])), Refusal::Invalid(_)));
    assert_eq!(events(&store), before);

    let replaced = one(&mut store, Command::ReplaceRow {
        row: ids[0].clone(),
        values: row(json!(4), None).values,
        author: "test".into(),
        source: "mcp".into(),
        reason: "typo".into(),
    });
    let retire = |row: &str| Command::RetireRow { row: row.into(), reason: "done".into() };
    assert_eq!(refusal(&mut store, retire(&ids[0])), Refusal::RowNotActive(ids[0].clone()));
    assert_eq!(refusal(&mut store, retire("nothing")), Refusal::UnknownRow("nothing".into()));
    let drop_table = Command::DropTable { table: table.clone(), reason: "unused".into() };
    assert_eq!(refusal(&mut store, drop_table.clone()), Refusal::TableNotEmpty(2));
    run(&mut store, &[retire(&replaced), retire(&ids[1]), drop_table]).unwrap();
    assert_eq!(refusal(&mut store, add(vec![row(json!(1), None)])), Refusal::UnknownTable(table.clone()));
    assert_eq!(one(&mut store, create("harvest")), table, "the dropped table comes back");

    let memory = check(&store, dir.path());
    assert_eq!(memory.tables().next().unwrap().row_log.len(), 3);
}

#[test]
fn files_are_superseded_and_retired() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let file = |name: &str, replaces: Option<String>| Command::StoreFile {
        folder: "garden".into(),
        file: NewFile { name: name.into(), mime: "text/plain".into(), size: 3, sha256: "a".repeat(64), replaces, ..Default::default() },
    };
    let first = one(&mut store, file("plan.txt", None));
    let second = one(&mut store, file("plan.txt", Some(first.clone())));
    assert_eq!(refusal(&mut store, file("plan.txt", Some(first.clone()))), Refusal::FileNotActive(first.clone()));
    assert!(matches!(refusal(&mut store, file("../plan", None)), Refusal::Invalid(_)));
    let retire = |file: &str| Command::RetireFile { file: file.into(), reason: "old".into() };
    one(&mut store, retire(&second));
    assert_eq!(refusal(&mut store, retire(&second)), Refusal::FileNotActive(second.clone()));
    assert_eq!(refusal(&mut store, retire("nothing")), Refusal::UnknownFile("nothing".into()));

    // A file moved by the current release keeps its identifier in both folders.
    let moved = one(&mut store, file("map.txt", None));
    one(&mut store, retire(&moved));
    let record = json!({ "id": moved, "name": "map.txt", "sha256": "a".repeat(64) });
    store.append(ACCOUNT, "root", crate::event::EventKind::FileStored, "test", record).unwrap();
    one(&mut store, retire(&moved));
    let state = store.state().unwrap();
    let copy = state.files.get(&(ACCOUNT.into(), "root".into(), moved)).unwrap();
    assert_eq!(copy.reason.as_deref(), Some("old"));
    check(&store, dir.path());
}

#[test]
fn a_refused_command_leaves_the_whole_call_unwritten() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let before = events(&store);
    let answer = run(&mut store, &[folder("shed", None), note("shed", "n1", "Tools"), note("nowhere", "n2", "Lost")]);
    assert!(matches!(answer, Err(Error::Refused(Refusal::UnknownFolder(_)))));
    assert_eq!(events(&store), before);
    assert!(!store.state().unwrap().spaces.contains_key(&(ACCOUNT.to_string(), "shed".to_string())));
    check(&store, dir.path());
}

#[test]
fn concurrent_writers_never_fork_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    one(&mut store, note("garden", "n1", "Draft"));
    let path = dir.path().join("memory.db");
    let writers: Vec<_> = (0..4)
        .map(|writer| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(path).unwrap();
                run(&mut store, &[Command::ReplaceNote {
                    folder: "garden".into(),
                    note: "n1".into(),
                    id: None,
                    title: format!("Writer {writer}"),
                    body: String::new(),
                    tags: None,
                    source: None,
                }])
            })
        })
        .collect();
    let answers: Vec<_> = writers.into_iter().map(|writer| writer.join().unwrap()).collect();
    assert_eq!(answers.iter().filter(|answer| answer.is_ok()).count(), 1, "{answers:?}");
    check(&store, dir.path());
}

#[cfg(feature = "bots")]
#[test]
fn the_bot_of_a_folder_follows_it_in_the_same_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    crate::bots::lifecycle::insert_bot(store.conn(), ACCOUNT, "garden", 1).unwrap();
    let retired = |store: &Store| -> bool {
        store
            .conn()
            .query_row("SELECT retired_at IS NOT NULL FROM bots WHERE space = 'garden'", [], |row| row.get(0))
            .unwrap()
    };
    let retire = Command::RetireFolder { folder: "garden".into() };
    assert!(run(&mut store, &[retire.clone(), note("garden", "n1", "Late")]).is_err());
    assert!(!retired(&store), "a refused call leaves the bot live");
    one(&mut store, retire);
    assert!(retired(&store));
    one(&mut store, folder("garden", Some("root")));
    assert!(!retired(&store));
}

#[test]
fn the_caller_may_date_a_note_and_name_a_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("memory.db")).unwrap();
    let columns = vec![BaseColumn { name: "count".into(), kind: "integer".into(), required: false }];
    let made = run(&mut store, &[
        Command::SaveFolder { folder: "garden".into(), label: None, parent: None },
        Command::CreateNote {
            folder: "garden".into(),
            id: Some("n1".into()),
            text: NoteText { title: "Sown".into(), at: Some(1_700_000_000), ..Default::default() },
        },
        Command::CreateTable { folder: "garden".into(), name: "Log".into(), columns },
    ])
    .unwrap();
    let table = made[2].ids[0].clone();
    let row = NewRow { id: Some("r1".into()), values: serde_json::json!({ "count": 1 }).as_object().cloned().unwrap(), ..Default::default() };
    let add = Command::AddRows { table, rows: vec![row] };
    assert_eq!(run(&mut store, std::slice::from_ref(&add)).unwrap()[0].ids, ["r1"]);
    assert_eq!(store.state().unwrap().note(ACCOUNT, "garden", "n1").unwrap().created_at, 1_700_000_000);
    assert!(matches!(run(&mut store, &[add]), Err(Error::Refused(Refusal::IdTaken(_)))));
}

