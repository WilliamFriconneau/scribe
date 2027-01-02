// SPDX-License-Identifier: AGPL-3.0-only
//! Tasks in the log (#386): the import, the events written with each card change, and the
//! reconciliation.

use std::path::Path;

use arcula_core::{
    CardState, Claim, Command, Error, EventKind, Memory, NewCard, Refusal, Store, TaskBy, TaskDifference, Writer,
};
use rusqlite::Connection;

const ACCOUNT: &str = "a";

fn opened(dir: &Path) -> Store {
    let mut store = Store::open(dir.join("memory.db")).unwrap();
    let folder = Command::SaveFolder { folder: "garden".into(), label: Some("Garden".into()), parent: None };
    Memory::write(&mut store, ACCOUNT, "test", &[folder]).unwrap();
    store
}

/// A second connection, writing as a release without task events would.
fn raw(dir: &Path) -> Connection {
    Connection::open(dir.join("memory.db")).unwrap()
}

fn task_events(store: &Store) -> usize {
    store.verify_chain().unwrap();
    store
        .events()
        .unwrap()
        .iter()
        .filter(|event| matches!(event.kind, EventKind::TaskSaved | EventKind::TaskCommented))
        .count()
}

fn add(store: &Store, title: &str, now: i64) -> String {
    let new = NewCard { space: "garden", title, body: "made up", ..Default::default() };
    store.card_add(ACCOUNT, &new, "someone", now).unwrap()
}

fn differences(store: &mut Store) -> Vec<TaskDifference> {
    store.reconcile_tasks(ACCOUNT, false).unwrap().differences
}

#[test]
fn before_the_import_no_event_of_a_new_kind_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let id = add(&store, "Trim the hedge", 100);
    store.card_comment(ACCOUNT, &id, "someone", "first", 101).unwrap();
    store.card_move(ACCOUNT, &id, CardState::Done, Writer::Person("someone"), 102).unwrap();
    assert_eq!(task_events(&store), 0);

    // Checking writes nothing either.
    let report = store.reconcile_tasks(ACCOUNT, false).unwrap();
    assert_eq!((report.tasks, report.comments, report.appended), (1, 1, 0));
    assert_eq!(report.differences.len(), 1);
    assert_eq!(report.differences[0].what[0], "missing");
    assert_eq!(task_events(&store), 0);
    add(&store, "Water", 103);
    assert_eq!(task_events(&store), 0);
}

#[test]
fn the_import_gives_each_card_and_comment_one_counterpart() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let first = add(&store, "Trim the hedge", 100);
    let second = add(&store, "Water", 101);
    store.card_comment(ACCOUNT, &first, "someone", "one", 102).unwrap();
    store.card_comment(ACCOUNT, &first, "other", "two", 103).unwrap();
    store.card_retire(ACCOUNT, &second, "not needed", Writer::Person("someone"), 104).unwrap();

    let report = store.reconcile_tasks(ACCOUNT, true).unwrap();
    assert_eq!((report.tasks, report.comments, report.appended), (2, 2, 4));
    assert_eq!(task_events(&store), 4);
    let memory = Memory::read(dir.path().join("memory.db"), None).unwrap();
    let tasks: Vec<_> = memory.tasks().collect();
    assert_eq!(tasks.len(), 2);
    let task = tasks.iter().find(|task| task.id == first).unwrap();
    assert_eq!((task.folder.as_str(), task.text("title")), ("garden", Some("Trim the hedge")));
    assert_eq!(task.comments.iter().map(|c| c.body.as_str()).collect::<Vec<_>>(), ["one", "two"]);
    assert_eq!(task.history.len(), store.card_history(ACCOUNT, &first).unwrap().len());
    let retired = tasks.iter().find(|task| task.id == second).unwrap();
    assert_eq!(retired.text("retired_reason"), Some("not needed"));

    // The payload of an import names its source, original author and time.
    let imported = store.events().unwrap().into_iter().find(|event| event.kind == EventKind::TaskCommented).unwrap();
    assert_eq!(imported.payload["import"]["table"], "card_comments");
    assert_eq!(imported.payload["import"]["author"], "someone");
    assert_eq!(imported.payload["import"]["at"], 102);

    // Replayed: nothing is added twice.
    let again = store.reconcile_tasks(ACCOUNT, true).unwrap();
    assert_eq!((again.appended, again.differences.len()), (0, 0));
    assert_eq!(task_events(&store), 4);
}

#[test]
fn after_the_import_every_card_change_is_in_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    store.reconcile_tasks(ACCOUNT, true).unwrap();
    let person = Writer::Person("someone");

    let id = add(&store, "Trim the hedge", 100);
    assert_eq!(differences(&mut store), []);
    let Claim::Won { token, .. } = store.card_claim(ACCOUNT, &id, "agent", 101).unwrap() else { panic!("claim") };
    assert_eq!(differences(&mut store), []);
    store.card_comment(ACCOUNT, &id, "agent", "started", 102).unwrap();
    store.card_release(ACCOUNT, &id, &token, 103).unwrap();
    store.card_move(ACCOUNT, &id, CardState::ToCheck, person, 104).unwrap();
    store.card_block(ACCOUNT, &id, Some("borrowed tool"), person, 105).unwrap();
    store.card_block(ACCOUNT, &id, None, person, 106).unwrap();
    store.card_assign(ACCOUNT, &id, Some("agent"), person, 107).unwrap();
    store.card_result(ACCOUNT, &id, Some("done"), Some("1.0"), Some("proof"), person, 108).unwrap();
    store.card_retire(ACCOUNT, &id, "over", person, 109).unwrap();
    assert_eq!(differences(&mut store), []);
    assert_eq!(task_events(&store), 11);
    // A claim token is never logged.
    assert!(store.events().unwrap().iter().all(|event| !event.payload.to_string().contains(&token)));
}

#[test]
fn what_another_release_wrote_is_reported_and_appended() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let id = add(&store, "Trim the hedge", 100);
    let gone = add(&store, "Water", 101);
    store.reconcile_tasks(ACCOUNT, true).unwrap();

    let old = raw(dir.path());
    old.execute("UPDATE cards SET title = 'Trim it', priority = 2 WHERE id = ?1", [&id]).unwrap();
    old.execute(
        "INSERT INTO card_comments (account, card_id, at, author, body) VALUES ('a', ?1, 5, 'old', 'late')",
        [&id],
    )
    .unwrap();
    old.execute("DELETE FROM cards WHERE id = ?1", [&gone]).unwrap();

    let found = differences(&mut store);
    assert_eq!(found[0].what, ["card.priority", "card.title", "comment 1"]);
    assert_eq!((found[1].task.as_str(), found[1].log_only), (gone.as_str(), true));

    assert_eq!(store.reconcile_tasks(ACCOUNT, true).unwrap().appended, 2);
    // A task found in the log only is reported again, never removed.
    let left = differences(&mut store);
    assert_eq!(left.len(), 1);
    assert!(left[0].log_only);
    assert_eq!(store.state().unwrap().tasks.len(), 2);
}

#[test]
fn the_memory_core_writes_tasks_in_the_tables_and_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let before = add(&store, "Written before", 100);
    let write = |store: &mut Store, actor: &str, command: Command| Memory::write(store, ACCOUNT, actor, &[command]);

    // The first task command brings the cards already there into the log.
    let receipt = write(
        &mut store,
        "someone",
        Command::AddTask {
            folder: "garden".into(),
            title: "Water".into(),
            body: "made up".into(),
            priority: 1,
            due: None,
            repeats: None,
        },
    )
    .unwrap()
    .remove(0);
    let id = receipt.ids[0].clone();
    assert_eq!(receipt.events, 2);
    assert_eq!(differences(&mut store), []);

    let by = TaskBy::Person;
    for command in [
        Command::MoveTask { task: id.clone(), state: CardState::InProgress, by: by.clone() },
        Command::AssignTask { task: id.clone(), assignee: Some("agent".into()), by: by.clone() },
        Command::BlockTask { task: id.clone(), reason: Some("rain".into()), by: by.clone() },
        Command::BlockTask { task: id.clone(), reason: None, by: by.clone() },
        Command::CommentTask { task: id.clone(), body: "a word".into() },
        Command::RetireTask { task: before.clone(), reason: "over".into(), by: by.clone() },
    ] {
        write(&mut store, "someone", command).unwrap();
    }
    assert_eq!(differences(&mut store), []);
    assert_eq!(store.card(ACCOUNT, &id, 200).unwrap().unwrap().assignee.as_deref(), Some("agent"));
    assert_eq!(store.card_comments(ACCOUNT, &id).unwrap().len(), 1);
    assert_eq!(store.state().unwrap().tasks.len(), 2);

    // The claim of another agent stops an agent, and nothing of the call is written.
    store.card_claim(ACCOUNT, &id, "holder", arcula_core::now()).unwrap();
    let events = task_events(&store);
    let refused = Memory::write(
        &mut store,
        ACCOUNT,
        "agent",
        &[
            Command::CommentTask { task: id.clone(), body: "never kept".into() },
            Command::MoveTask { task: id.clone(), state: CardState::Done, by: TaskBy::Agent { token: None } },
        ],
    );
    assert!(matches!(refused, Err(Error::Refused(Refusal::TaskHeld(holder))) if holder == "holder"));
    assert_eq!(task_events(&store), events);
    assert_eq!(store.card_comments(ACCOUNT, &id).unwrap().len(), 1);
    let unknown = write(&mut store, "someone", Command::CommentTask { task: before, body: "late".into() });
    assert!(matches!(unknown, Err(Error::Refused(Refusal::UnknownTask(_)))));
}

#[cfg(feature = "bots")]
#[test]
fn every_ticket_change_is_in_the_log() {
    use arcula_core::tickets::{Actor, Extras, TicketState};

    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    store.reconcile_tasks(ACCOUNT, true).unwrap();
    let scope = vec!["garden".to_string()];
    let (person, bot) = (Actor::Person("someone".into()), Actor::Bot("garden".into()));
    let make = |store: &Store, title: &str| {
        store.ticket_create(ACCOUNT, &scope, "garden", title, "", None, &person, 100).unwrap()
    };
    let first = make(&store, "First");
    let second = make(&store, "Second");
    assert_eq!(differences(&mut store), []);

    store.ticket_update(ACCOUNT, &scope, &first.id, Some("Renamed"), None, Some(2), arcula_core::tickets::Dates::default(), None, &person, 101).unwrap();
    let claimed = store.ticket_claim(ACCOUNT, &scope, &first.id, &bot, None, 102).unwrap();
    store.ticket_release(ACCOUNT, &scope, &first.id, &bot, Some(claimed.version), 103).unwrap();
    let waits = Extras { waiting_on: std::slice::from_ref(&second.id), ..Default::default() };
    let raw = store.ticket_get(ACCOUNT, &scope, &first.id, 104).unwrap().ticket;
    store.ticket_transition(ACCOUNT, &scope, &first.id, TicketState::Waiting, raw.version, &bot, &waits, 104).unwrap();
    assert_eq!(differences(&mut store), []);
    // Closing what is waited on frees the other ticket.
    store
        .ticket_transition(ACCOUNT, &scope, &second.id, TicketState::Done, second.version, &bot, &Extras::default(), 105)
        .unwrap();
    assert_eq!(differences(&mut store), []);
    let freed = store.ticket_get(ACCOUNT, &scope, &first.id, 106).unwrap().ticket;
    assert_eq!(freed.state, TicketState::Open);
    let asks = Extras { question: Some("Which one?"), ..Default::default() };
    store.ticket_transition(ACCOUNT, &scope, &first.id, TicketState::NeedsYou, freed.version, &bot, &asks, 107).unwrap();
    store.ticket_comment(ACCOUNT, &scope, &first.id, &person, "This one", None, 108).unwrap();
    assert_eq!(differences(&mut store), []);
    // An expired lease gives the ticket back.
    store.ticket_claim(ACCOUNT, &scope, &first.id, &bot, None, 109).unwrap();
    store.ticket_reap(ACCOUNT, 1_000_000).unwrap();
    assert_eq!(differences(&mut store), []);
    let state = store.state().unwrap();
    let task = state.tasks.get(&(ACCOUNT.to_string(), first.id.clone())).unwrap();
    assert_eq!(task.text("state"), Some("a_faire"));
    assert!(task.ticket.is_some());
}
