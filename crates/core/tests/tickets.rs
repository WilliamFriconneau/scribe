// SPDX-License-Identifier: AGPL-3.0-only
//! Tickets on a file database: concurrent claims from separate connections, and the upgrade
//! of a database left at the previous bots schema version (invented data).
#![cfg(feature = "bots")]

use std::sync::{Arc, Barrier};

use arcula_core::bots::schema::{version, SCHEMA_VERSION};
use arcula_core::tickets::{Actor, TicketError, TicketState};
use arcula_core::{NewCard, Store};
use rusqlite::Connection;

fn scope() -> Vec<String> {
    vec!["home".to_string()]
}

#[test]
fn two_bots_claiming_at_once_never_both_hold_the_ticket() {
    for _ in 0..20 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("arcula.db");
        let store = Store::open(&path).unwrap();
        store.create_account("alice", None).unwrap();
        let person = Actor::Person("alice".into());
        let ticket = store.ticket_create("alice", &scope(), "home", "Race", "", None, &person, 100).unwrap();
        drop(store);
        let barrier = Arc::new(Barrier::new(2));
        let handles: Vec<_> = ["one", "two"]
            .into_iter()
            .map(|name| {
                let (path, id, barrier) = (path.clone(), ticket.id.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let store = Store::open(&path).unwrap();
                    barrier.wait();
                    store.ticket_claim("alice", &scope(), &id, &Actor::Bot(name.into()), Some(1), 200)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
        let won: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
        assert_eq!(won.len(), 1, "exactly one claim wins: {results:?}");
        assert!(results.iter().any(|r| matches!(r, Err(TicketError::Stale { .. }) | Err(TicketError::Held { .. }))));
        let store = Store::open(&path).unwrap();
        let holders: i64 = Connection::open(&path)
            .unwrap()
            .query_row("SELECT count(*) FROM card_claims WHERE card_id = ?1", [&ticket.id], |row| row.get(0))
            .unwrap();
        assert_eq!(holders, 1);
        let now = store.ticket_get("alice", &scope(), &ticket.id, 201).unwrap().ticket;
        assert_eq!(now.state, TicketState::InProgress);
        assert_eq!(now.holder.unwrap().actor, won[0].holder.as_ref().unwrap().actor);
    }
}

#[test]
fn a_database_at_the_previous_schema_version_upgrades_and_keeps_its_cards() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let card = NewCard { space: "home", title: "Old card", ..Default::default() };
    let id = store.card_add("alice", &card, "alice", 10).unwrap();
    drop(store);
    // Put it back as version 2 left it: no ticket table, version 2.
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE ticket_meta; UPDATE bots_schema_version SET version = 2;").unwrap();
    assert_eq!(version(&conn).unwrap(), Some(2));
    drop(conn);
    // Opening runs the upgrade.
    let store = Store::open(&path).unwrap();
    assert_eq!(version(&Connection::open(&path).unwrap()).unwrap(), Some(SCHEMA_VERSION));
    let ticket = store.ticket_get("alice", &scope(), &id, 20).unwrap().ticket;
    assert_eq!((ticket.title.as_str(), ticket.state, ticket.version), ("Old card", TicketState::Open, 0));
    let count: i64 =
        Connection::open(&path).unwrap().query_row("SELECT count(*) FROM cards", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 1);
}
