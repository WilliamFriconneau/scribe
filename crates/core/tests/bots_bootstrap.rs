// SPDX-License-Identifier: AGPL-3.0-only
//! Bootstrap of the bots and migration of the cards to tickets, on a synthetic memory:
//! idempotent, no note and no card touched, every card a ticket with its state mapped.
#![cfg(feature = "bots")]

use std::collections::BTreeSet;

use arcula_core::bots::schema::{migrate_down, migrate_up};
use arcula_core::tickets::Actor;
use arcula_core::{EventKind, NewCard, Store};
use rusqlite::Connection;
use serde_json::json;

const ACCOUNT: &str = "tester";

fn card_digest(path: &std::path::Path) -> String {
    let conn = Connection::open(path).unwrap();
    let mut statement = conn
        .prepare("SELECT id, space, title, body, state, blocked_reason, retired_reason, updated_at FROM cards ORDER BY id")
        .unwrap();
    let rows: Vec<String> = statement
        .query_map([], |row| {
            Ok((0..8).map(|i| format!("{:?}", row.get_ref(i).unwrap())).collect::<Vec<_>>().join("|"))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows.join("\n")
}

fn seed(path: &std::path::Path) -> Store {
    let mut store = Store::open(path).unwrap();
    store.create_account(ACCOUNT, None).unwrap();
    for (space, parent) in [("dev", None), ("app", Some("dev")), ("home", None), ("old", None)] {
        store.append(ACCOUNT, space, EventKind::SpaceLabeled, "t", json!({ "label": space, "parent": parent })).unwrap();
    }
    store.append(ACCOUNT, "old", EventKind::SpaceRetired, "t", json!({})).unwrap();
    // A folder that only has a note and was never declared.
    store
        .append(ACCOUNT, "loose", EventKind::NoteCreated, "t", json!({ "title": "n", "body": "b", "tags": [], "pinned": false }))
        .unwrap();
    store
        .append(ACCOUNT, "dev", EventKind::NoteCreated, "t", json!({ "title": "rules", "body": "text", "tags": ["instructions"], "pinned": true }))
        .unwrap();
    let card = |space, title| store.card_add(ACCOUNT, &NewCard { space, title, ..Default::default() }, "t", 10).unwrap();
    let ids = [card("dev", "a"), card("app", "b"), card("app", "c"), card("home", "d"), card("old", "e"), card("dev", "f")];
    let conn = Connection::open(path).unwrap();
    conn.execute("UPDATE cards SET state = 'en_cours' WHERE id = ?1", [&ids[1]]).unwrap();
    conn.execute("UPDATE cards SET state = 'a_controler' WHERE id = ?1", [&ids[2]]).unwrap();
    conn.execute("UPDATE cards SET state = 'fait' WHERE id = ?1", [&ids[3]]).unwrap();
    conn.execute("UPDATE cards SET blocked_reason = 'waiting' WHERE id = ?1", [&ids[5]]).unwrap();
    store
}

#[test]
fn bootstrap_creates_every_missing_bot_and_changes_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = seed(&path);
    let state = store.state().unwrap();
    let cards_before = card_digest(&path);

    let dry = store.bots_bootstrap(&state, ACCOUNT, "demo", Some("dev"), true, 1000).unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.spaces.live, 4, "dev, app, home and the undeclared folder; the retired one is out");
    assert_eq!(dry.spaces.created.len(), 4);
    assert!(store.bots_of(ACCOUNT).unwrap().is_empty(), "a dry run writes nothing");

    let first = store.bots_bootstrap(&state, ACCOUNT, "demo", Some("dev"), false, 1000).unwrap();
    assert_eq!(first.spaces.created.len(), 4);
    assert_eq!(first.spaces.settings_created, 4);
    let bots = store.bots_of(ACCOUNT).unwrap();
    assert_eq!(bots.keys().cloned().collect::<BTreeSet<_>>(), ["app", "dev", "home", "loose"].map(String::from).into());
    assert!(bots.values().all(|bot| bot.retired_at.is_none() && bot.instructions.is_empty()));
    assert!(store.bot_settings_of(ACCOUNT).unwrap().values().all(|s| s.provider.as_deref() == Some("demo")));

    let second = store.bots_bootstrap(&state, ACCOUNT, "demo", Some("dev"), false, 2000).unwrap();
    assert!(second.spaces.created.is_empty() && second.spaces.settings_created == 0, "idempotent");
    assert_eq!(second.events, first.events, "the journal is untouched");
    assert_eq!(card_digest(&path), cards_before, "no card changed");
    assert_eq!(store.state().unwrap().notes.len(), state.notes.len());
}

#[test]
fn a_configured_provider_is_kept_and_a_retired_bot_is_reported_not_revived() {
    let dir = tempfile::tempdir().unwrap();
    let store = seed(&dir.path().join("arcula.db"));
    let state = store.state().unwrap();
    store.bots_bootstrap(&state, ACCOUNT, "demo", None, false, 1).unwrap();
    // The owner picks another provider for one bot, then a later run must not overwrite it.
    let conn = Connection::open(dir.path().join("arcula.db")).unwrap();
    conn.execute("UPDATE bot_settings SET provider = 'other' WHERE space = 'home'", []).unwrap();
    conn.execute("UPDATE bots SET retired_at = 5 WHERE space = 'app'", []).unwrap();
    let report = store.bots_bootstrap(&state, ACCOUNT, "demo", None, false, 2).unwrap();
    assert_eq!(report.spaces.retired_bot_on_live_space, ["app"]);
    assert_eq!(store.bot_settings_of(ACCOUNT).unwrap()["home"].provider.as_deref(), Some("other"));
    assert!(store.bot("tester", "app").unwrap().unwrap().retired_at.is_some());
}

#[test]
fn every_card_of_a_live_folder_is_a_ticket_with_its_state_mapped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = seed(&path);
    let state = store.state().unwrap();
    let report = store.bots_bootstrap(&state, ACCOUNT, "demo", None, false, 1000).unwrap();
    assert_eq!(report.cards.total, 6);
    assert_eq!(report.cards.visible_as_tickets, 5);
    assert_eq!(report.cards.in_other_spaces, 1, "the card of the retired folder is kept, listed nowhere");
    assert_eq!(report.cards.with_metadata, 0, "metadata is created lazily, on the first change");
    let states: Vec<(&str, usize)> = report.cards.by_state.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    assert_eq!(states, [("done", 1), ("in_progress", 1), ("needs_review", 1), ("open", 1), ("waiting", 1)]);

    let scope: Vec<String> = ["dev", "app", "home", "loose"].map(String::from).into();
    let tickets = store.tickets_in(ACCOUNT, &scope, None, true, 200, 2000).unwrap();
    assert_eq!(tickets.len(), report.cards.visible_as_tickets);
    assert!(tickets.iter().all(|ticket| ticket.version == 0), "no metadata row was created by listing");
    let again = store.bots_bootstrap(&state, ACCOUNT, "demo", None, false, 3000).unwrap();
    assert_eq!(again.cards.by_state, report.cards.by_state);
    let _ = Actor::Person("x".into());
}

#[test]
fn rollback_drops_the_bots_and_leaves_cards_and_notes_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = seed(&path);
    let state = store.state().unwrap();
    store.bots_bootstrap(&state, ACCOUNT, "demo", None, false, 1000).unwrap();
    let before = card_digest(&path);
    let conn = Connection::open(&path).unwrap();
    migrate_down(&conn).unwrap();
    assert_eq!(card_digest(&path), before);
    migrate_up(&conn).unwrap();
    drop(conn);
    let report = store.bots_bootstrap(&state, ACCOUNT, "demo", None, false, 2000).unwrap();
    assert_eq!(report.spaces.created.len(), 4, "the bootstrap can run again after a rollback");
    assert_eq!(card_digest(&path), before);
    assert_eq!(store.state().unwrap().notes.len(), state.notes.len());
}
