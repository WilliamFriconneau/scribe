// SPDX-License-Identifier: AGPL-3.0-only
//! Exchanges in the log (#387): the import, the events written with each chat change, the
//! reconciliation, and a chain that stays valid when a text is gone.
#![cfg(feature = "bots")]

use std::path::Path;

use arcula_core::bots::write::RunEnd;
use arcula_core::{Command, Error, EventKind, Exchange, ExchangeDifference, Memory, Refusal, Store};
use rusqlite::Connection;
use serde_json::json;

const ACCOUNT: &str = "a";

fn opened(dir: &Path) -> Store {
    let mut store = Store::open(dir.join("memory.db")).unwrap();
    let folder = Command::SaveFolder { folder: "garden".into(), label: Some("Garden".into()), parent: None };
    Memory::write(&mut store, ACCOUNT, "test", &[folder]).unwrap();
    assert!(store.bot_ensure(ACCOUNT, "garden", 10).unwrap());
    store
}

/// A second connection, writing as a release without exchange events would.
fn raw(dir: &Path) -> Connection {
    Connection::open(dir.join("memory.db")).unwrap()
}

/// The exchange events, as (kind, payload text).
fn logged(store: &Store) -> Vec<(EventKind, String)> {
    store.verify_chain().unwrap();
    let kinds = [EventKind::MessagePosted, EventKind::RunChanged, EventKind::ApprovalDecided, EventKind::WidgetAnswered];
    store
        .events()
        .unwrap()
        .into_iter()
        .filter(|event| kinds.contains(&event.kind))
        .map(|event| (event.kind, event.payload.to_string()))
        .collect()
}

/// One turn: a question, a run with its answer, and an approval. Every text holds `SECRET`.
fn turn(store: &Store) -> (i64, i64) {
    store.bot_add_message(ACCOUNT, "garden", None, "user", "SECRET question", "[]", 100).unwrap();
    let run = store.bot_run_start(ACCOUNT, "garden", None, "demo", Some("model-1"), 101).unwrap();
    let answer = store.bot_add_message(ACCOUNT, "garden", Some(run), "assistant", "", "[]", 102).unwrap();
    let events = r#"[{"type":"widget","id":"r1-SECRET","kind":"approval","props":{"summary":"SECRET"}}]"#;
    store.bot_update_message(ACCOUNT, "garden", answer, "SECRET answer", events).unwrap();
    store.bot_run_finish(ACCOUNT, run, RunEnd::Failed, 3, 2, Some("SECRET failure"), 103).unwrap();
    let detail = json!({ "action": "allow", "kind": "approval" });
    assert!(store.bot_widget_settle(ACCOUNT, "garden", "r1-SECRET", &detail, 104).unwrap());
    (run, answer)
}

fn differences(store: &mut Store) -> Vec<ExchangeDifference> {
    store.reconcile_exchanges(ACCOUNT, false).unwrap().differences
}

#[test]
fn before_the_import_no_event_of_a_new_kind_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    turn(&store);
    assert_eq!(logged(&store), []);

    // Checking writes nothing either.
    let report = store.reconcile_exchanges(ACCOUNT, false).unwrap();
    assert_eq!((report.runs, report.messages, report.decisions, report.appended), (1, 2, 1, 0));
    assert_eq!(report.differences.len(), 4);
    assert!(report.differences.iter().all(|difference| difference.what == ["missing"]));
    store.bot_add_message(ACCOUNT, "garden", None, "user", "more", "[]", 105).unwrap();
    assert_eq!(logged(&store), []);
}

#[test]
fn the_import_gives_each_row_one_counterpart_without_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    turn(&store);

    let report = store.reconcile_exchanges(ACCOUNT, true).unwrap();
    assert_eq!(report.appended, 4);
    let events = logged(&store);
    let kinds: Vec<EventKind> = events.iter().map(|(kind, _)| *kind).collect();
    use EventKind::{ApprovalDecided, MessagePosted, RunChanged};
    assert_eq!(kinds, [RunChanged, MessagePosted, MessagePosted, ApprovalDecided]);
    assert!(events.iter().all(|(_, payload)| !payload.contains("SECRET") && payload.contains("\"import\"")));

    let second = store.reconcile_exchanges(ACCOUNT, true).unwrap();
    assert_eq!((second.appended, second.differences.len()), (0, 0));
    assert_eq!(logged(&store).len(), 4);
}

#[test]
fn once_imported_every_chat_write_appends_its_event() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    store.reconcile_exchanges(ACCOUNT, true).unwrap();

    let (run, answer) = turn(&store);
    // Question, run, empty answer, answer, end of the run, decision.
    assert_eq!(logged(&store).len(), 6);
    assert_eq!(differences(&mut store), []);
    assert!(logged(&store).iter().all(|(_, payload)| !payload.contains("SECRET")));

    // Nothing changes, nothing is appended.
    let (content, events): (String, String) = raw(dir.path())
        .query_row("SELECT content, events FROM bot_messages WHERE id = ?1", [answer], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    store.bot_update_message(ACCOUNT, "garden", answer, &content, &events).unwrap();
    store.bot_run_finish(ACCOUNT, run + 100, RunEnd::Succeeded, 0, 0, None, 106).unwrap();
    assert!(!store.bot_widget_settle(ACCOUNT, "garden", "r1-SECRET", &json!({}), 107).unwrap());
    assert_eq!(logged(&store).len(), 6);

    // A run left running is closed with its event; a decision taken back leaves the log in step.
    store.bot_run_start(ACCOUNT, "garden", None, "demo", None, 108).unwrap();
    assert_eq!(store.bot_runs_fail_stale(ACCOUNT, 109).unwrap(), 1);
    store.bot_widget_unsettle(ACCOUNT, "garden", "r1-SECRET").unwrap();
    assert_eq!(logged(&store).len(), 9);
    assert_eq!(differences(&mut store), []);
}

#[test]
fn a_write_without_events_is_found_by_content_and_appended() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    let (run, answer) = turn(&store);
    store.reconcile_exchanges(ACCOUNT, true).unwrap();

    // What an older release does after a rollback: the tables move, the log does not.
    let conn = raw(dir.path());
    conn.execute("UPDATE bot_messages SET content = 'edited' WHERE id = ?1", [answer]).unwrap();
    conn.execute("UPDATE bot_runs SET state = 'succeeded' WHERE id = ?1", [run]).unwrap();
    conn.execute(
        "INSERT INTO bot_messages (account, space, role, content, created_at) VALUES (?1, 'garden', 'user', 'late', 200)",
        [ACCOUNT],
    )
    .unwrap();

    let found = differences(&mut store);
    let what: Vec<(Exchange, String)> = found.iter().map(|d| (d.exchange, d.what.join(","))).collect();
    assert_eq!(
        what,
        [
            (Exchange::Run, "state".to_string()),
            (Exchange::Message, "content".to_string()),
            (Exchange::Message, "missing".to_string()),
        ]
    );
    assert_eq!(store.reconcile_exchanges(ACCOUNT, true).unwrap().appended, 3);
    assert_eq!(differences(&mut store), []);

    // A row gone from the tables is reported, never removed.
    conn.execute("DELETE FROM bot_messages WHERE content = 'late'", []).unwrap();
    let found = differences(&mut store);
    assert_eq!(found.len(), 1);
    assert!(found[0].log_only);
    assert_eq!(store.reconcile_exchanges(ACCOUNT, true).unwrap().appended, 0);
}

#[test]
fn the_chain_stays_valid_when_the_texts_and_their_salts_are_gone() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    store.reconcile_exchanges(ACCOUNT, true).unwrap();
    turn(&store);
    let checked = store.verify_chain().unwrap();
    let before = logged(&store);

    // No command erases: done by hand, as a future one would.
    let conn = raw(dir.path());
    conn.execute_batch(
        "UPDATE bot_messages SET content = '', events = '[]';
         UPDATE bot_runs SET error = NULL;
         DELETE FROM exchange_salts;",
    )
    .unwrap();

    assert_eq!(store.verify_chain().unwrap(), checked);
    assert_eq!(logged(&store), before);
    let report = store.reconcile_exchanges(ACCOUNT, true).unwrap();
    assert_eq!((report.differences.len(), report.appended, report.erased), (0, 0, 3));
    let salts: i64 = conn.query_row("SELECT COUNT(*) FROM exchange_salts", [], |row| row.get(0)).unwrap();
    assert_eq!(salts, 0);

    // A text without its salt is not an erasure: it is sealed again.
    conn.execute("UPDATE bot_messages SET content = 'back' WHERE role = 'user'", []).unwrap();
    assert_eq!(differences(&mut store).len(), 1);
    assert_eq!(store.reconcile_exchanges(ACCOUNT, true).unwrap().appended, 1);
    assert_eq!(differences(&mut store), []);
}

#[test]
fn the_same_text_has_another_fingerprint_in_each_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    store.reconcile_exchanges(ACCOUNT, true).unwrap();
    store.bot_add_message(ACCOUNT, "garden", None, "user", "yes", "[]", 100).unwrap();
    store.bot_add_message(ACCOUNT, "garden", None, "user", "yes", "[]", 100).unwrap();
    let digests: Vec<serde_json::Value> =
        store.events().unwrap().into_iter().filter_map(|event| event.payload.get("content").cloned()).collect();
    assert_eq!(digests.len(), 2);
    assert_ne!(digests[0], digests[1]);
}

#[test]
fn the_memory_core_writes_exchanges_that_the_chat_reads() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = opened(dir.path());
    // Written before the log holds the chat: imported by the first command.
    store.bot_add_message(ACCOUNT, "garden", None, "user", "old", "[]", 50).unwrap();

    let write = |store: &mut Store, command: Command| Memory::write(store, ACCOUNT, "test", &[command]);
    let start = Command::StartRun { folder: "garden".into(), provider: "demo".into(), model: None, parent: None };
    let run: i64 = write(&mut store, start).unwrap()[0].ids[0].parse().unwrap();
    let post = Command::PostMessage { folder: "garden".into(), role: "assistant".into(), text: "new".into(), run: Some(run) };
    write(&mut store, post).unwrap();
    let finish = Command::FinishRun { run, end: RunEnd::Succeeded, input_tokens: 1, output_tokens: 1, error: None };
    write(&mut store, finish).unwrap();
    let answer = Command::AnswerWidget { folder: "garden".into(), widget: "w".into(), kind: "choices".into(), action: "choose".into() };
    assert_eq!(write(&mut store, answer.clone()).unwrap()[0].events, 1);
    assert_eq!(write(&mut store, answer).unwrap()[0].events, 0);

    assert_eq!(store.bot_messages_before(ACCOUNT, "garden", None, 10).unwrap().len(), 2);
    assert_eq!(store.bot_runs_of(ACCOUNT, "garden").unwrap()[0].state, "succeeded");
    assert_eq!(logged(&store).len(), 5);
    assert_eq!(logged(&store).last().unwrap().0, EventKind::WidgetAnswered);
    assert_eq!(differences(&mut store), []);

    let nowhere = Command::PostMessage { folder: "attic".into(), role: "user".into(), text: "x".into(), run: None };
    assert!(matches!(write(&mut store, nowhere), Err(Error::Refused(Refusal::UnknownFolder(_)))));
    let unknown = Command::FinishRun { run: run + 1, end: RunEnd::Failed, input_tokens: 0, output_tokens: 0, error: None };
    assert!(write(&mut store, unknown).is_err());
}
