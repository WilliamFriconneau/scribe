// SPDX-License-Identifier: AGPL-3.0-only
//! Walled folders: what is inside one is not readable from outside, and a request filed from
//! one stays inside it. All data here is made up.
#![cfg(all(feature = "bots", target_os = "linux"))]

use arcula_core::{EventKind, KeyAuth, Store};
use arcula_server::bots::stdio_memory::{Limits, MemoryCallJournal, MemoryScope, Mode, ScopedMemory};
use serde_json::{json, Value};
use std::path::PathBuf;

fn call(name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
}

/// assistants > inbox; home > dev > company; office > client.
fn rig() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("arcula.db");
    let store = Store::open(&db).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let app = arcula_server::app_at(store, false, db.clone());
    let mut memory = app.memory("alice").unwrap();
    for (name, parent) in [
        ("assistants", None),
        ("inbox", Some("assistants")),
        ("home", None),
        ("dev", Some("home")),
        ("company", Some("dev")),
        ("office", None),
        ("client", Some("office")),
    ] {
        memory.append("alice", name, EventKind::SpaceCreated, "test", json!({})).unwrap();
        memory.append("alice", name, EventKind::SpaceLabeled, "test", json!({ "label": name, "parent": parent })).unwrap();
    }
    drop(memory);
    for space in ["assistants", "dev", "company", "office", "client"] {
        let text = format!("note of {space}\nzebra secret-{space}");
        let reply = arcula_server::mcp::dispatch(&app, &KeyAuth::local("alice"), &call("remember", json!({ "space": space, "text": text }))).unwrap();
        assert_ne!(reply["result"]["isError"], json!(true), "{reply}");
    }
    drop(app);
    (root, db)
}

fn open(db: &PathBuf, space: &str, walled: &[&str]) -> ScopedMemory {
    let scope = MemoryScope {
        account: "alice".into(),
        space: space.into(),
        mode: Mode::ReadWrite,
        tools: None,
        session: "s".into(),
        general: "assistants".into(),
    };
    let walls: Vec<String> = walled.iter().map(|s| s.to_string()).collect();
    ScopedMemory::open_walled(db, scope, &walls, Limits::default(), Box::new(MemoryCallJournal::default())).unwrap()
}

fn answer(memory: &mut ScopedMemory, tool: &str, arguments: Value) -> (String, bool) {
    let reply = memory.handle_line(&call(tool, arguments).to_string()).unwrap();
    (reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), reply["result"]["isError"] == json!(true))
}

/// Everything a bot can see through the tools that list or search.
fn seen(memory: &mut ScopedMemory) -> String {
    [("recall", json!({ "query": "zebra", "full": true })), ("list", json!({ "full": true })), ("ticket_list", json!({}))]
        .into_iter()
        .map(|(tool, arguments)| answer(memory, tool, arguments).0)
        .collect()
}

#[test]
fn a_walled_folder_is_not_read_from_above_nor_from_a_neighbour() {
    let (_root, db) = rig();
    for space in ["home", "dev", "assistants"] {
        let text = seen(&mut open(&db, space, &["office", "company"]));
        for secret in ["secret-office", "secret-client", "secret-company"] {
            assert!(!text.contains(secret), "{space} reads {secret}");
        }
    }
    let (text, refused) = answer(&mut open(&db, "home", &["company"]), "list", json!({ "space": "company" }));
    assert!(refused, "{text}");
    assert!(seen(&mut open(&db, "company", &["company"])).contains("secret-company"), "the walled bot reads itself");
    assert!(seen(&mut open(&db, "dev", &[])).contains("secret-company"), "without walls nothing changes");
}

#[test]
fn a_request_filed_from_a_walled_folder_stays_inside_it() {
    let (_root, db) = rig();
    let request = json!({ "title": "zebra request", "text": "zebra secret-handoff" });
    let (filed, refused) = answer(&mut open(&db, "client", &["office"]), "handoff", request);
    assert!(!refused && filed.contains("\"folder\":\"office\""), "{filed}");
    for space in ["assistants", "home", "dev"] {
        assert!(!seen(&mut open(&db, space, &["office"])).contains("zebra request"), "{space} reads the request");
    }
    assert!(seen(&mut open(&db, "office", &["office"])).contains("zebra request"));
    // Without a wall the request lands in the general folder, where its bot reads it.
    let request = json!({ "title": "zebra open", "text": "zebra open" });
    answer(&mut open(&db, "client", &[]), "handoff", request);
    assert!(seen(&mut open(&db, "assistants", &[])).contains("zebra open"));
}
