// SPDX-License-Identifier: AGPL-3.0-only
//! Bot tables on a copy of a database made before they existed (invented data).
#![cfg(feature = "bots")]

use std::path::Path;

use arcula_core::bots::schema::{migrate_down, migrate_up, version, SCHEMA_VERSION};
use arcula_core::{NewCard, Store};
use rusqlite::Connection;

fn names(path: &Path) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut statement = conn
        .prepare("SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap();
    let rows = statement.query_map([], |row| row.get::<_, String>(0)).unwrap();
    rows.map(|row| row.unwrap()).collect()
}

fn card_count(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM cards", [], |row| row.get(0))
        .unwrap()
}

/// A database as an earlier build left it: accounts and cards, no bot table.
fn old_database(path: &Path) {
    let store = Store::open(path).unwrap();
    store.create_account("alice", None).unwrap();
    let card = NewCard { space: "garden", title: "Water the plants", ..Default::default() };
    store.card_add("alice", &card, "alice", 1000).unwrap();
    drop(store);
    migrate_down(&Connection::open(path).unwrap()).unwrap();
}

#[test]
fn applies_on_a_copy_and_rolls_back_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original.db");
    old_database(&original);
    let before = names(&original);
    assert!(!before.iter().any(|name| name.starts_with("bot")));
    let original_bytes = std::fs::read(&original).unwrap();

    let copy = dir.path().join("copy.db");
    std::fs::copy(&original, &copy).unwrap();

    // The normal open installs the tables; a second open changes nothing.
    drop(Store::open(&copy).unwrap());
    let after = names(&copy);
    for table in ["bots", "bot_messages", "bot_runs", "bot_settings", "bot_messages_fts"] {
        assert!(after.iter().any(|name| name == table), "{table}");
    }
    drop(Store::open(&copy).unwrap());
    assert_eq!(names(&copy), after);
    assert_eq!(card_count(&copy), 1);

    // A bot with a message, then the rollback.
    let conn = Connection::open(&copy).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         INSERT INTO bots (account, space, created_at, updated_at) VALUES ('alice', 'garden', 1, 1);
         INSERT INTO bot_messages (account, space, role, content, created_at)
             VALUES ('alice', 'garden', 'user', 'when to water', 1);",
    )
    .unwrap();
    assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
    migrate_down(&conn).unwrap();
    drop(conn);
    assert_eq!(names(&copy), before);
    assert_eq!(card_count(&copy), 1);

    // Applying again after a rollback works, and the original was never touched.
    migrate_up(&Connection::open(&copy).unwrap()).unwrap();
    assert_eq!(names(&copy), after);
    assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
}
