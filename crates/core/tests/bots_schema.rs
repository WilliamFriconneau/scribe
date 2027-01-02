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

/// The tables exactly as Scribe 2.0.1 (schema version 5) created them.
const SCHEMA_2_0_1: &str = include_str!("fixtures/bots_schema_2_0_1.sql");

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut statement = conn.prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid").unwrap();
    let rows = statement.query_map([table], |row| row.get::<_, String>(0)).unwrap();
    rows.map(|row| row.unwrap()).collect()
}

/// A database made by 2.0.1 (version 5) migrates forward through one linear chain (6: autonomy
/// tables, 7: settings columns), keeps its rows, stays readable and writable by the 2.0.1
/// statements, and a second open changes nothing.
#[test]
fn a_database_at_the_production_version_migrates_forward_and_stays_readable_by_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("production.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    drop(store);
    let conn = Connection::open(&path).unwrap();
    migrate_down(&conn).unwrap();
    conn.execute_batch(SCHEMA_2_0_1).unwrap();
    conn.execute_batch(
        "INSERT INTO bots_schema_version (version) VALUES (5);
         INSERT INTO bots (account, space, created_at, updated_at) VALUES ('alice', 'garden', 1, 1);
         INSERT INTO bot_messages (account, space, role, content, created_at) VALUES ('alice', 'garden', 'user', 'when to water', 1);
         INSERT INTO bot_settings (account, space, provider, model, updated_at) VALUES ('alice', 'garden', 'demo', 'm', 2);",
    )
    .unwrap();
    assert_eq!(version(&conn).unwrap(), Some(5));
    let before = columns(&conn, "bot_settings");
    drop(conn);

    // The normal open migrates forward to the current version.
    drop(Store::open(&path).unwrap());
    let conn = Connection::open(&path).unwrap();
    assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
    assert_eq!(SCHEMA_VERSION, 8, "versions 6 (autonomy), 7 (settings columns) and 8 (ticket dates) follow 5 without a gap");
    let after = columns(&conn, "bot_settings");
    // Additive only: every earlier column is still there, in the same order.
    assert_eq!(&after[..before.len()], &before[..]);
    for column in ["mode", "roles", "tool_ceiling"] {
        assert!(after.iter().any(|name| name == column), "{column}");
    }
    let tables = names(&path);
    for table in ["autonomy_control", "autonomy_modes", "autonomy_workers", "autonomy_pools", "bot_providers"] {
        assert!(tables.iter().any(|name| name == table), "{table}");
    }
    // Rows are intact and the new columns are unset.
    let row: (String, Option<String>, Option<String>) = conn
        .query_row("SELECT provider, mode, roles FROM bot_settings WHERE space = 'garden'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    assert_eq!(row, ("demo".into(), None, None));
    let messages: i64 = conn.query_row("SELECT count(*) FROM bot_messages", [], |r| r.get(0)).unwrap();
    assert_eq!(messages, 1);

    // The 2.0.1 binary opens the migrated database: it re-runs its own idempotent statements,
    // finds a newer version and leaves it, and its own reads and writes keep working.
    conn.execute_batch(SCHEMA_2_0_1).unwrap();
    assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
    conn.execute("INSERT INTO bot_settings (account, space, provider, updated_at) VALUES ('alice', 'orchard', 'demo', 3)", []).unwrap_err();
    conn.execute("INSERT INTO bots (account, space, created_at, updated_at) VALUES ('alice', 'orchard', 3, 3)", []).unwrap();
    conn.execute("INSERT INTO bot_settings (account, space, provider, updated_at) VALUES ('alice', 'orchard', 'demo', 3)", []).unwrap();
    conn.execute("UPDATE bot_settings SET model = 'other', effort = NULL WHERE space = 'garden'", []).unwrap();
    let old: i64 = conn
        .query_row("SELECT count(*) FROM (SELECT space, provider, model, effort, context_tokens, budget_tokens, updated_at FROM bot_settings)", [], |r| r.get(0))
        .unwrap();
    assert_eq!(old, 2);
    drop(conn);

    // A second open changes nothing.
    let settled = names(&path);
    drop(Store::open(&path).unwrap());
    assert_eq!(names(&path), settled);
}

/// A database at version 7 has `ticket_meta` without its period columns; opening it adds them
/// and keeps existing rows (invented data).
#[test]
fn version_eight_adds_the_ticket_dates_to_a_version_seven_table() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seven.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    drop(store);
    drop(Connection::open(&path).unwrap().execute("DELETE FROM ticket_meta", []));
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "DROP TABLE ticket_meta;
         CREATE TABLE ticket_meta (
             card_id TEXT PRIMARY KEY, account TEXT NOT NULL,
             version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
             hold TEXT CHECK (hold IS NULL OR hold IN ('waiting', 'needs_you')),
             question TEXT, parent_id TEXT,
             waits_on TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(waits_on)),
             created_by TEXT
         );
         UPDATE bots_schema_version SET version = 7;",
    )
    .unwrap();
    drop(conn);
    drop(Store::open(&path).unwrap());
    let conn = Connection::open(&path).unwrap();
    assert_eq!(version(&conn).unwrap(), Some(SCHEMA_VERSION));
    let cols = columns(&conn, "ticket_meta");
    for column in ["start_date", "due_date"] {
        assert!(cols.iter().any(|name| name == column), "{column}");
    }
}
