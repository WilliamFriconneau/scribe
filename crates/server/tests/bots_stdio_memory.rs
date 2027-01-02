// SPDX-License-Identifier: AGPL-3.0-only
//! STDIO memory for provider sessions (#263) and no memory outside Scribe (#266).
//!
//! The sandbox tests need Landlock and seccomp; when the kernel lacks them they
//! print `SKIPPED` (set `SCRIBE_REQUIRE_SANDBOX_TESTS=1` to make that a failure).
#![cfg(all(feature = "bots", target_os = "linux"))]

use arcula_core::{EventKind, KeyAuth, Store};
use arcula_server::bots::memory_guard::{
    GuardJournal, MemoryGuardJournal, NativeMemory, RootKind, RunContext, RunGuard, WatchRoot, WriteGuard,
};
use arcula_server::bots::memory_session::{MemorySession, MemorySessionSpec};
use arcula_server::bots::sandbox::{probe, Availability, LaunchSpec, Launcher, SandboxError, SandboxPolicy};
use arcula_server::bots::stdio_memory::{Limits, MemoryCallJournal, MemoryScope, Mode, ScopedMemory};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_scribe"))
}

fn available(test: &str) -> bool {
    match probe(&exe()) {
        Availability::Available => true,
        Availability::Unavailable(reason) => {
            if std::env::var_os("SCRIBE_REQUIRE_SANDBOX_TESTS").is_some() {
                panic!("sandbox required but unavailable: {reason}");
            }
            eprintln!("SKIPPED {test}: the sandbox is not available here ({reason})");
            false
        }
    }
}

struct Rig {
    root: tempfile::TempDir,
    db: PathBuf,
    workspace: PathBuf,
    ids: std::collections::BTreeMap<String, String>,
}

fn space(store: &mut Store, name: &str, parent: Option<&str>) {
    store.append("alice", name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    store.append("alice", name, EventKind::SpaceLabeled, "test", json!({ "label": name, "parent": parent })).unwrap();
}

fn call_json(name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
}

/// alice: root > house > garden, root > projects. One note in each.
fn rig() -> Rig {
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("data").join("arcula.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let workspace = root.path().join("workspaces").join("node-a");
    std::fs::create_dir_all(&workspace).unwrap();
    let store = Store::open(&db).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bob", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let app = arcula_server::app_at(store, false, db.clone());
    let mut memory = app.memory("alice").unwrap();
    for (name, parent) in [("root", None), ("house", Some("root")), ("garden", Some("house")), ("projects", Some("root"))] {
        space(&mut memory, name, parent);
    }
    drop(memory);
    let admin = KeyAuth::local("alice");
    let mut ids = std::collections::BTreeMap::new();
    for (space, title) in [("house", "boiler"), ("garden", "hedge"), ("projects", "launch"), ("root", "family")] {
        let reply = arcula_server::mcp::dispatch(
            &app,
            &admin,
            &call_json("remember", json!({ "space": space, "text": format!("{title} marker-{space}\nfact about {title}") })),
        )
        .unwrap();
        assert_ne!(reply["result"]["isError"], json!(true), "{reply}");
        let body: Value = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let id = body["fact"]["id"].as_str().unwrap_or_else(|| panic!("no id in {body}")).to_string();
        ids.insert(space.to_string(), id);
    }
    drop(app);
    Rig { root, db, workspace, ids }
}

fn scope(mode: Mode, tools: Option<&[&str]>) -> MemoryScope {
    MemoryScope {
        account: "alice".into(),
        space: "house".into(),
        mode,
        tools: tools.map(|t| t.iter().map(|s| s.to_string()).collect()),
        session: "sess-1".into(),
        general: "root".into(),
    }
}

fn open(rig: &Rig, scope: MemoryScope, limits: Limits) -> (ScopedMemory, Arc<MemoryCallJournal>) {
    struct Shared(Arc<MemoryCallJournal>);
    impl arcula_server::bots::stdio_memory::CallJournal for Shared {
        fn record(&self, record: &arcula_server::bots::stdio_memory::CallRecord) {
            self.0.record(record)
        }
    }
    let journal = Arc::new(MemoryCallJournal::default());
    let memory = ScopedMemory::open(&rig.db, scope, limits, Box::new(Shared(journal.clone()))).unwrap();
    (memory, journal)
}

fn ask(memory: &mut ScopedMemory, request: Value) -> Value {
    memory.handle_line(&request.to_string()).expect("an answer")
}

fn tool_names(memory: &mut ScopedMemory) -> Vec<String> {
    let reply = ask(memory, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    reply["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

fn text(reply: &Value) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn refused_with(reply: &Value, code: &str) {
    assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
    assert!(text(reply).contains(code), "expected {code} in {reply}");
}

#[test]
fn only_memory_tools_are_offered() {
    let rig = rig();
    let (mut rw, _) = open(&rig, scope(Mode::ReadWrite, None), Limits::default());
    let names = tool_names(&mut rw);
    for needed in ["recall", "read", "list", "remember", "supersede", "card_add"] {
        assert!(names.iter().any(|n| n == needed), "missing {needed}: {names:?}");
    }
    for forbidden in ["space_create", "space_move", "space_retire", "keys_list", "janitor_run", "import_status", "alias_set", "move", "status", "storage_list", "health_ingest"] {
        assert!(!names.iter().any(|n| n == forbidden), "{forbidden} must not be offered");
    }
    let (mut ro, _) = open(&rig, scope(Mode::ReadOnly, None), Limits::default());
    let names = tool_names(&mut ro);
    assert!(names.iter().any(|n| n == "recall"));
    assert!(!names.iter().any(|n| n == "remember" || n == "supersede" || n == "card_add"), "{names:?}");
    let (mut narrow, _) = open(&rig, scope(Mode::ReadWrite, Some(&["recall"])), Limits::default());
    assert_eq!(tool_names(&mut narrow), vec!["recall".to_string()]);
    let unknown = ScopedMemory::open(&rig.db, scope(Mode::ReadOnly, Some(&["remember"])), Limits::default(), Box::new(MemoryCallJournal::default()));
    assert!(unknown.is_err(), "a read only session cannot ask for a write tool");
}

#[test]
fn the_bot_works_in_its_folder_and_direct_parent_and_is_refused_outside() {
    let rig = rig();
    let (mut memory, journal) = open(&rig, scope(Mode::ReadWrite, None), Limits::default());
    // Inside: own space, a child, and the direct parent.
    for space in ["house", "garden", "root"] {
        let reply = ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": space })));
        assert_ne!(reply["result"]["isError"], json!(true), "{reply}");
        assert!(text(&reply).contains(&format!("marker-{space}")), "{reply}");
    }
    let written = ask(&mut memory, call_json("remember", json!({ "space": "garden", "text": "shed key\nkept in the shed" })));
    assert_ne!(written["result"]["isError"], json!(true), "{written}");
    // Outside: a sibling and a space that does not exist.
    for space in ["projects", "nowhere"] {
        refused_with(&ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": space }))), "");
    }
    // The parent is readable and writable, the sibling and an unknown space are not.
    let parent_read = ask(&mut memory, call_json("read", json!({ "id": rig.ids["root"] })));
    assert_ne!(parent_read["result"]["isError"], json!(true), "{parent_read}");
    assert!(text(&parent_read).contains("fact about family"), "{parent_read}");
    let parent = ask(&mut memory, call_json("remember", json!({ "space": "root", "text": "parent correction\nfiled from the house" })));
    assert_ne!(parent["result"]["isError"], json!(true), "{parent}");
    for space in ["projects", "nowhere"] {
        refused_with(&ask(&mut memory, call_json("remember", json!({ "space": space, "text": "x\ny" }))), "");
        refused_with(&ask(&mut memory, call_json("read", json!({ "id": "x" }))), "");
    }
    // A note of another space cannot be opened by its id, nor one of the subtree of another bot.
    let other = ask(&mut memory, call_json("read", json!({ "id": rig.ids["projects"] })));
    refused_with(&other, "");
    assert!(!text(&other).contains("fact about launch"), "{other}");
    let own = ask(&mut memory, call_json("read", json!({ "id": rig.ids["garden"] })));
    assert!(text(&own).contains("fact about hedge"), "{own}");
    // A space hidden in a nested argument is refused too.
    let nested = ask(&mut memory, call_json("remember_many", json!({ "notes": [{ "space": "projects", "text": "a\nb" }] })));
    refused_with(&nested, "outside_perimeter");
    // Without a space, a search reaches the folder, its subtree and its direct parent, never a sibling.
    let wide = ask(&mut memory, call_json("recall", json!({ "query": "marker" })));
    let body = text(&wide);
    assert!(body.contains("marker-root") && body.contains("marker-house") && !body.contains("marker-projects"), "{body}");
    let records = journal.records();
    assert!(records.iter().all(|r| r.bot == "house" && r.session == "sess-1" && !r.spaces.is_empty()));
    assert!(records.iter().any(|r| r.outcome == "refused" && r.spaces == vec!["projects".to_string()]));
    assert!(records.iter().any(|r| r.outcome == "ok" && r.tool == "remember" && r.spaces == vec!["garden".to_string()]));
    assert!(records.iter().any(|r| r.outcome == "ok" && r.tool == "remember" && r.spaces == vec!["root".to_string()]));
}

#[test]
fn a_folder_bot_reads_and_writes_notes_todo_and_tables_in_its_own_folder_and_its_direct_parent_only() {
    let rig = rig();
    // Tables already exist in the folder, its parent and a sibling; the bot adds rows.
    let app = arcula_server::app_at(Store::open(&rig.db).unwrap(), false, rig.db.clone());
    let admin = KeyAuth::local("alice");
    let table = |space: &str, name: &str| {
        let reply = arcula_server::mcp::dispatch(
            &app,
            &admin,
            &call_json("base_create", json!({ "space": space, "name": name, "columns": [{ "name": "Item", "kind": "text", "required": true }] })),
        )
        .unwrap();
        assert_ne!(reply["result"]["isError"], json!(true), "{reply}");
        let body: Value = serde_json::from_str(&text(&reply)).unwrap();
        body["id"].as_str().unwrap().to_string()
    };
    let own_base = table("house", "Boiler log");
    let parent_base = table("root", "Tiles");
    let sibling_base = table("projects", "Launch plan");
    drop(app);
    let (mut memory, journal) = open(&rig, scope(Mode::ReadWrite, None), Limits::default());
    // Own folder: read and write notes, todo and tables.
    let own_note = ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": "house" })));
    assert!(text(&own_note).contains("marker-house"), "{own_note}");
    let own_row = ask(&mut memory, call_json("base_add", json!({ "base": own_base, "rows": [{ "values": { "Item": "filter" } }] })));
    assert_ne!(own_row["result"]["isError"], json!(true), "{own_row}");
    let own_rows = ask(&mut memory, call_json("base_rows", json!({ "base": own_base })));
    assert!(text(&own_rows).contains("filter"), "{own_rows}");
    assert_ne!(ask(&mut memory, call_json("remember", json!({ "space": "house", "text": "boiler note\nsecond line" })))["result"]["isError"], json!(true));
    assert_ne!(ask(&mut memory, call_json("card_add", json!({ "space": "house", "title": "fix boiler" })))["result"]["isError"], json!(true));
    // Direct parent: read notes, and read and write notes, todo and tables.
    let parent_recall = ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": "root" })));
    assert!(text(&parent_recall).contains("marker-root"), "{parent_recall}");
    let parent_read = ask(&mut memory, call_json("read", json!({ "id": rig.ids["root"] })));
    assert!(text(&parent_read).contains("fact about family"), "{parent_read}");
    let parent_list = ask(&mut memory, call_json("list", json!({ "space": "root" })));
    assert!(text(&parent_list).contains(&rig.ids["root"]), "{parent_list}");
    let parent_note = ask(&mut memory, call_json("remember", json!({ "space": "root", "text": "parent correction\nfiled from the house" })));
    assert_ne!(parent_note["result"]["isError"], json!(true), "{parent_note}");
    let parent_card = ask(&mut memory, call_json("card_add", json!({ "space": "root", "title": "call the roofer" })));
    assert_ne!(parent_card["result"]["isError"], json!(true), "{parent_card}");
    let parent_cards = ask(&mut memory, call_json("card_list", json!({ "space": "root" })));
    assert!(text(&parent_cards).contains("call the roofer"), "{parent_cards}");
    let parent_ticket = ask(&mut memory, call_json("ticket_create", json!({ "space": "root", "title": "order the tiles", "priority": 1 })));
    assert_ne!(parent_ticket["result"]["isError"], json!(true), "{parent_ticket}");
    let created: Value = serde_json::from_str(&text(&parent_ticket)).unwrap();
    let ticket_id = created["ticket"]["id"].as_str().unwrap().to_string();
    assert_eq!((created["ticket"]["space"].as_str(), created["ticket"]["author"].as_str()), (Some("root"), Some("bot:house")), "{created}");
    let parent_ticket_read = ask(&mut memory, call_json("ticket_get", json!({ "ticket": ticket_id })));
    assert!(text(&parent_ticket_read).contains("order the tiles"), "{parent_ticket_read}");
    let parent_tickets = ask(&mut memory, call_json("ticket_list", json!({ "space": "root" })));
    assert!(text(&parent_tickets).contains(&ticket_id), "{parent_tickets}");
    let parent_comment = ask(&mut memory, call_json("ticket_comment", json!({ "ticket": ticket_id, "text": "tiles chosen" })));
    assert_ne!(parent_comment["result"]["isError"], json!(true), "{parent_comment}");
    let parent_row = ask(&mut memory, call_json("base_add", json!({ "base": parent_base, "rows": [{ "values": { "Item": "terracotta" } }] })));
    assert_ne!(parent_row["result"]["isError"], json!(true), "{parent_row}");
    let parent_bases = ask(&mut memory, call_json("base_list", json!({ "space": "root" })));
    assert!(text(&parent_bases).contains("Tiles"), "{parent_bases}");
    let parent_rows = ask(&mut memory, call_json("base_rows", json!({ "base": parent_base })));
    assert!(text(&parent_rows).contains("terracotta"), "{parent_rows}");
    let parent_rows_body: Value = serde_json::from_str(&text(&parent_rows)).unwrap();
    assert_eq!(parent_rows_body["items"][0]["author"], "bot:house", "{parent_rows_body}");
    // Siblings, unrelated spaces and nested argument names are refused for reads and writes.
    for space in ["projects", "nowhere"] {
        refused_with(&ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": space }))), "");
    }
    refused_with(&ask(&mut memory, call_json("read", json!({ "id": rig.ids["projects"] }))), "");
    refused_with(&ask(&mut memory, call_json("list", json!({ "space": "projects" }))), "outside_perimeter");
    refused_with(&ask(&mut memory, call_json("card_list", json!({ "space": "projects" }))), "outside_perimeter");
    refused_with(&ask(&mut memory, call_json("ticket_list", json!({ "space": "projects" }))), "outside_perimeter");
    refused_with(&ask(&mut memory, call_json("base_list", json!({ "space": "projects" }))), "outside_perimeter");
    let sibling_row = ask(&mut memory, call_json("base_add", json!({ "base": sibling_base, "rows": [{ "values": { "Item": "no" } }] })));
    assert_eq!(sibling_row["result"]["isError"], json!(true), "{sibling_row}");
    for (name, args, code) in [
        ("remember", json!({ "space": "projects", "text": "sibling\nno" }), "outside_perimeter"),
        ("remember", json!({ "space": "nowhere", "text": "unknown\nno" }), "unknown_space"),
        ("remember_many", json!({ "notes": [{ "space": "projects", "text": "nested\nno" }] }), "outside_perimeter"),
        ("remember", json!({ "space": "house", "also_in": ["projects"], "text": "copy\nno" }), "outside_perimeter"),
        ("card_add", json!({ "space": "projects", "title": "sibling todo" }), "outside_perimeter"),
        ("ticket_create", json!({ "space": "projects", "title": "sibling ticket" }), "outside_perimeter"),
    ] {
        refused_with(&ask(&mut memory, call_json(name, args)), code);
    }
    let records = journal.records();
    assert!(records.iter().any(|r| r.outcome == "ok" && r.tool == "recall" && r.spaces == vec!["root".to_string()] && r.bot == "house"));
    assert!(records.iter().any(|r| r.outcome == "ok" && r.tool == "base_add" && r.spaces == vec!["house".to_string()] && r.bot == "house"));
    assert!(records.iter().any(|r| r.outcome == "refused" && r.spaces == vec!["projects".to_string()]));
    drop(memory);
    // The parent writes keep the bot as author in the note history and in the stored rows.
    let store = Store::open(&rig.db.parent().unwrap().join("accounts").join("alice").join("arcula.db")).unwrap();
    let events = store.events().unwrap();
    assert!(
        events.iter().any(|e| e.space == "root" && e.actor == "bot:house" && e.payload["body"].as_str().is_some_and(|b| b.contains("parent correction"))),
        "the parent folder write is attributed to the bot: {events:?}"
    );
    assert!(
        events.iter().any(|e| e.space == "root" && e.actor == "bot:house" && e.payload.to_string().contains("terracotta")),
        "the parent table write is attributed to the bot: {events:?}"
    );
}

#[test]
fn a_folder_bot_never_reads_a_grandparent_or_an_unrelated_folder() {
    let rig = rig();
    let mut garden = scope(Mode::ReadWrite, None);
    garden.space = "garden".into();
    let (mut memory, _) = open(&rig, garden, Limits::default());
    // Direct parent house is readable and writable.
    assert!(text(&ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": "house" })))).contains("marker-house"));
    assert!(text(&ask(&mut memory, call_json("read", json!({ "id": rig.ids["house"] })))).contains("fact about boiler"));
    let parent_write = ask(&mut memory, call_json("remember", json!({ "space": "house", "text": "hedge note\nfrom the garden" })));
    assert_ne!(parent_write["result"]["isError"], json!(true), "{parent_write}");
    // Grandparent root and unrelated projects stay refused for reads and writes.
    for space in ["root", "projects"] {
        refused_with(&ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": space }))), "outside_perimeter");
        refused_with(&ask(&mut memory, call_json("read", json!({ "id": rig.ids[space] }))), "");
        refused_with(&ask(&mut memory, call_json("remember", json!({ "space": space, "text": "no\nno" }))), "outside_perimeter");
    }
}

#[test]
fn a_read_only_session_cannot_write_and_admin_tools_do_not_exist() {
    let rig = rig();
    let (mut memory, journal) = open(&rig, scope(Mode::ReadOnly, None), Limits::default());
    refused_with(&ask(&mut memory, call_json("remember", json!({ "space": "house", "text": "x\ny" }))), "tool_not_allowed");
    refused_with(&ask(&mut memory, call_json("space_create", json!({ "name": "new", "parent": "root" }))), "tool_not_allowed");
    refused_with(&ask(&mut memory, call_json("keys_list", json!({}))), "tool_not_allowed");
    let reply = ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": "house" })));
    assert!(text(&reply).contains("marker-house"));
    let parent = ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": "root" })));
    assert!(text(&parent).contains("marker-root"), "{parent}");
    refused_with(&ask(&mut memory, call_json("remember", json!({ "space": "root", "text": "x\ny" }))), "tool_not_allowed");
    assert_eq!(journal.records().iter().filter(|r| r.outcome == "refused").count(), 4);
}

#[test]
fn payloads_and_call_counts_are_bounded() {
    let rig = rig();
    let limits = Limits { max_request_bytes: 512, max_response_bytes: 200, max_calls: 4 };
    let (mut memory, journal) = open(&rig, scope(Mode::ReadWrite, None), limits);
    let big = "x".repeat(2000);
    let reply = ask(&mut memory, call_json("remember", json!({ "space": "house", "text": big })));
    assert_eq!(reply["error"]["code"], json!(-32600));
    // A normal answer larger than the bound is replaced by an error.
    refused_with(&ask(&mut memory, call_json("recall", json!({ "query": "marker", "space": "house" }))), "response_too_large");
    for _ in 0..3 {
        ask(&mut memory, call_json("list", json!({ "space": "house" })));
    }
    refused_with(&ask(&mut memory, call_json("list", json!({ "space": "house" }))), "session_call_limit");
    assert!(journal.records().len() >= 5);
}

#[test]
fn the_serve_loop_skips_a_long_line_and_goes_on() {
    let rig = rig();
    let limits = Limits { max_request_bytes: 300, ..Limits::default() };
    let (memory, _) = open(&rig, scope(Mode::ReadOnly, None), limits);
    let long = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{}\"}}\n", "m".repeat(5000));
    let ping = "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n";
    let input = format!("{long}{ping}");
    let mut out = Vec::new();
    arcula_server::bots::stdio_memory::serve(memory, input.as_bytes(), &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["error"]["code"], json!(-32600));
    assert_eq!(lines[1]["id"], json!(2));
}

fn session_spec(rig: &Rig, id: &str, mode: Mode) -> MemorySessionSpec {
    let channel = rig.workspace.join("tmp");
    std::fs::create_dir_all(&channel).unwrap();
    MemorySessionSpec {
        exe: exe(),
        db: rig.db.clone(),
        account: "alice".into(),
        space: "house".into(),
        mode,
        tools: None,
        general: "root".into(),
        session: id.into(),
        channel_parent: channel,
        journal: rig.root.path().join("data").join("memory-calls.jsonl"),
    }
}

/// Talk MCP through the relay from a bash script and print each answer.
fn dialog_script(entry: &arcula_server::bots::stdio_memory::McpStdioEntry) -> String {
    let command = std::iter::once(entry.command.to_string_lossy().into_owned())
        .chain(entry.args.iter().cloned())
        .map(|a| format!("'{a}'"))
        .collect::<Vec<_>>()
        .join(" ");
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"recall","arguments":{"query":"marker","space":"garden"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"remember","arguments":{"space":"garden","text":"shed key\\nin the shed"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"recall","arguments":{"query":"marker","space":"projects"}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"remember","arguments":{"space":"root","text":"parent correction\nfrom the house"}}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"remember","arguments":{"space":"projects","text":"sibling\nno"}}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"recall","arguments":{"query":"marker","space":"root"}}}"#,
    ];
    let mut script = format!("coproc R {{ {command}; }}\nsend() {{ printf '%s\\n' \"$1\" >&\"${{R[1]}}\"; IFS= read -r -t 20 -u \"${{R[0]}}\" line; echo \"RESP $line\"; }}\n");
    for request in requests {
        script.push_str(&format!("send '{request}'\n"));
    }
    script
}

#[tokio::test]
async fn a_sandboxed_agent_uses_the_memory_over_the_pipe_and_leaks_nothing() {
    if !available("a_sandboxed_agent_uses_the_memory_over_the_pipe_and_leaks_nothing") {
        return;
    }
    let rig = rig();
    let session = MemorySession::start(session_spec(&rig, "sess-leak", Mode::ReadWrite)).unwrap();
    assert!(MemorySession::start(session_spec(&rig, "sess-leak", Mode::ReadWrite)).is_err(), "one process per session");
    let mut script = dialog_script(session.entry());
    script.push_str("echo '--- ENV'; env\necho '--- FILES'; find \"$HOME\" -type f 2>/dev/null | head -50\n");
    script.push_str("echo '--- CONTENT'; find \"$HOME\" -type f -exec cat {} + 2>/dev/null | head -c 20000\n");
    script.push_str("echo '--- DATA'; cat '");
    script.push_str(&rig.db.to_string_lossy());
    script.push_str("' 2>/dev/null | head -c 100; ls '");
    script.push_str(&rig.db.parent().unwrap().to_string_lossy());
    script.push_str("' 2>/dev/null\n");
    let policy = SandboxPolicy::new(&rig.workspace).with_forbidden(rig.db.parent().unwrap());
    let launcher = Launcher::with_helper(policy, exe()).unwrap();
    let spec = LaunchSpec {
        program: "bash".into(),
        args: vec!["-c".into(), script],
        read_only: vec![session.sandbox_read_only().to_path_buf()],
        ..LaunchSpec::default()
    };
    let mut command = launcher.command(&spec).unwrap();
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = launcher.spawn(&mut command).unwrap();
    let output = tokio::time::timeout(Duration::from_secs(90), child.wait_with_output()).await.unwrap().unwrap();
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    let responses: Vec<Value> = out
        .lines()
        .filter_map(|l| l.strip_prefix("RESP "))
        .map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("not json: {l:?}\nstderr: {err}")))
        .collect();
    assert_eq!(responses.len(), 8, "stdout: {out}\nstderr: {err}");
    // initialize and tools/list work through the pipe.
    assert!(responses[0]["result"]["serverInfo"].is_object());
    let names: Vec<&str> = responses[1]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"recall") && names.contains(&"remember") && !names.contains(&"space_create"));
    // Inside the folder and its direct parent: allowed. Siblings: refused.
    assert!(text(&json!({ "result": responses[2]["result"] })).contains("marker-garden"));
    assert_ne!(responses[3]["result"]["isError"], json!(true), "{}", responses[3]);
    refused_with(&json!({ "result": responses[4]["result"] }), "outside_perimeter");
    assert_ne!(responses[5]["result"]["isError"], json!(true), "{}", responses[5]);
    refused_with(&json!({ "result": responses[6]["result"] }), "outside_perimeter");
    assert!(text(&json!({ "result": responses[7]["result"] })).contains("marker-root"));
    // Leaks: environment, arguments, files, stdout carry no token and no data path.
    let data_dir = rig.db.parent().unwrap().to_string_lossy().into_owned();
    let db_name = "arcula.db";
    let mut surface = out.clone();
    surface.push_str(&err);
    surface.push_str(&session.entry().args.join(" "));
    surface.push_str(&session.entry().command.to_string_lossy());
    assert!(session.entry().env.is_empty());
    let env_part = out.split("--- ENV").nth(1).unwrap().split("--- FILES").next().unwrap();
    assert!(!env_part.contains("ARCULA") && !env_part.contains("TOKEN") && !env_part.contains("KEY"), "{env_part}");
    let data_part = out.split("--- DATA").nth(1).unwrap();
    assert!(!data_part.contains("SQLite") && !data_part.contains("arcula.db"), "the data directory must be unreachable: {data_part}");
    let without_probe = surface.replace(&format!("cat '{}'", rig.db.to_string_lossy()), "");
    let checked = without_probe.split("--- DATA").next().unwrap().to_string() + &session.entry().args.join(" ");
    for secret in [data_dir.as_str(), db_name, "bearer", "Bearer ", "sk-", "arcula-core"] {
        assert!(!checked.contains(secret), "leaked `{secret}` in: {checked}");
    }
    // The call journal has the three tool calls and the two refusals, with bot and session.
    let journal = std::fs::read_to_string(rig.root.path().join("data").join("memory-calls.jsonl")).unwrap();
    assert!(journal.lines().filter(|l| l.contains("\"refused\"")).count() >= 2, "{journal}");
    assert!(journal.contains("\"bot\":\"house\"") && journal.contains("\"session\":\"sess-leak\""));
    // Teardown: the pipes disappear with the session and a new session id can start.
    let dir = session.entry().args[1].clone();
    session.stop();
    assert!(!Path::new(&dir).exists());
    MemorySession::start(session_spec(&rig, "sess-leak", Mode::ReadOnly)).unwrap().stop();
}

// ------------------------------------------------------------------ #266

async fn run_guarded(rig: &Rig, policy: SandboxPolicy, script: &str) -> String {
    let launcher = Launcher::with_helper(policy, exe()).unwrap();
    let spec = LaunchSpec { program: "bash".into(), args: vec!["-c".into(), script.into()], ..LaunchSpec::default() };
    let mut command = launcher.command(&spec).unwrap();
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let child = launcher.spawn(&mut command).unwrap();
    let output = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output()).await.unwrap().unwrap();
    let _ = rig;
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn guarded_policy(rig: &Rig) -> SandboxPolicy {
    SandboxPolicy::new(&rig.workspace).with_forbidden(rig.db.parent().unwrap()).with_write_guard(WriteGuard::default())
}

const ATTEMPTS: &str = r#"
try() { name="$1"; shift; if "$@" 2>/dev/null; then echo "$name allowed"; else echo "$name refused"; fi; }
try root_markdown      bash -c 'echo note > "$HOME/notes.md"'
try root_memory_file   bash -c 'echo note > "$HOME/MEMORY.md"'
try instruction_file   bash -c 'echo note > "$HOME/CLAUDE.md"'
try native_folder      mkdir -p "$HOME/.claude/projects/p/memory"
try native_folder_pi   mkdir "$HOME/.pi"
try native_config_file bash -c 'echo {} > "$HOME/.claude.json"'
try nested_config      mkdir -p "$HOME/.config/claude"
try new_top_level_dir  mkdir "$HOME/elsewhere"
try write_in_work      bash -c 'echo code > work_file.rs'
try write_in_tmp       bash -c 'echo scratch > "$TMPDIR/scratch.bin"'
try markdown_in_work   bash -c 'echo note > notes.md'
try native_in_work     bash -c 'mkdir -p .claude && echo x > .claude/memory.json'
pwd
"#;

#[tokio::test]
async fn a_guarded_agent_cannot_write_notes_memory_files_or_native_folders() {
    if !available("a_guarded_agent_cannot_write_notes_memory_files_or_native_folders") {
        return;
    }
    let rig = rig();
    let journal = Arc::new(MemoryGuardJournal::default());
    let run = RunGuard::begin(
        vec![WatchRoot { path: rig.workspace.clone(), kind: RootKind::Workspace }],
        Some(0),
        WriteGuard::default(),
        rig.root.path().join("quarantine"),
        RunContext { node: "node-a".into(), session: "sess-guard".into() },
    );
    let out = run_guarded(&rig, guarded_policy(&rig), ATTEMPTS).await;
    for refused in ["root_markdown", "root_memory_file", "instruction_file", "native_folder", "native_folder_pi", "native_config_file", "nested_config", "new_top_level_dir"] {
        assert!(out.contains(&format!("{refused} refused")), "{refused} must be refused by the kernel:\n{out}");
    }
    for allowed in ["write_in_work", "write_in_tmp"] {
        assert!(out.contains(&format!("{allowed} allowed")), "{allowed} must work:\n{out}");
    }
    assert!(out.trim_end().ends_with("/work"), "the agent starts in its work directory:\n{out}");
    for name in ["notes.md", "MEMORY.md", "CLAUDE.md", ".claude", ".pi", ".claude.json"] {
        assert!(!rig.workspace.join(name).exists(), "{name} was created in the workspace root");
    }
    // Inside the writable directory the kernel cannot match names: the bypass is
    // allowed there, and the scanner is what catches it.
    assert!(out.contains("markdown_in_work allowed") && out.contains("native_in_work allowed"), "{out}");
    let journal_dyn: &dyn GuardJournal = journal.as_ref();
    let failure = run.check(journal_dyn).unwrap_err();
    assert_eq!(failure.code, "memory_outside_scribe");
    let found: Vec<&str> = failure.violations.iter().map(|v| v.path.as_str()).collect();
    assert!(found.contains(&"work/notes.md") && found.contains(&"work/.claude/memory.json"), "{found:?}");
    assert!(!found.contains(&"work/work_file.rs"));
    assert!(!rig.workspace.join("work/notes.md").exists(), "quarantined");
    assert!(rig.root.path().join("quarantine/sess-guard").read_dir().unwrap().count() >= 2);
    let kinds: Vec<_> = journal.events().iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&"memory_violation") && kinds.contains(&"run_failed"));
    assert!(journal.events().iter().all(|e| e.session.as_deref() == Some("sess-guard") && e.node == "node-a"));
}

#[test]
fn the_launcher_refuses_a_provider_whose_memory_cannot_be_disabled() {
    let rig = rig();
    let launcher = Launcher::with_helper(guarded_policy(&rig), exe()).unwrap();
    let mut spec = LaunchSpec { program: "bash".into(), ..LaunchSpec::default() };
    let off = NativeMemory { can_disable: true, flags: vec!["--no-memory".into()], env: Default::default(), config_files: vec![] };
    spec.native_memory = Some(NativeMemory { can_disable: false, ..off.clone() });
    let refused = launcher.command(&spec).unwrap_err();
    assert!(matches!(refused, SandboxError::Memory(ref r) if r.code == "native_memory_cannot_be_disabled"), "{refused}");
    spec.native_memory = Some(off);
    assert!(launcher.command(&spec).is_ok());
    // A launcher for real agent CLIs also refuses a descriptor that says nothing.
    let strict = Launcher::with_helper(guarded_policy(&rig), exe()).unwrap().require_native_memory_declaration();
    spec.native_memory = None;
    assert!(matches!(strict.command(&spec).unwrap_err(), SandboxError::Memory(ref r) if r.code == "native_memory_undeclared"));
}

#[test]
fn a_child_policy_cannot_drop_or_widen_the_guard() {
    use arcula_server::bots::sandbox::policy::{is_within, merge};
    let rig = rig();
    let parent = guarded_policy(&rig);
    let child = parent.narrowed_to(rig.workspace.join("sub"));
    let mut open = child.clone();
    open.guard = None;
    let merged = merge(&parent, &open).unwrap();
    assert!(merged.policy.guard.is_some(), "the guard is kept");
    let mut wide = child.clone();
    wide.guard = Some(WriteGuard { writable: ["work".to_string(), "other".to_string()].into(), docs_allow: ["work/docs".to_string()].into() });
    let merged = merge(&parent, &wide).unwrap();
    let guard = merged.policy.guard.unwrap();
    assert_eq!(guard.writable, ["work".to_string()].into());
    assert!(guard.docs_allow.is_empty(), "documentation access is never added by a child");
    assert!(is_within(&merge(&parent, &child).unwrap().policy, &parent));
}

#[test]
fn laws_are_read_through_the_resolver_inside_the_perimeter() {
    use arcula_core::laws::{create_item, ItemKind, NewItem, Tree};
    let rig = rig();
    let store = Store::open(&rig.db).unwrap();
    let app = arcula_server::app_at(store, false, rig.db.clone());
    let mut memory = app.memory("alice").unwrap();
    let state = memory.state().unwrap();
    let parents = ["root", "house", "garden", "projects"]
        .map(|name| (name.to_string(), state.spaces.get(&("alice".to_string(), name.to_string())).and_then(|s| s.parent.clone())))
        .into();
    let tree = Tree::new(parents, None);
    for (space, kind, text) in [("root", ItemKind::Law, "law of the root"), ("garden", ItemKind::Law, "law of the garden"), ("projects", ItemKind::Law, "law of projects")] {
        let new = NewItem { kind: Some(kind), text: text.into(), ..NewItem::default() };
        create_item(&mut memory, &state, &tree, "alice", space, &new, "test", 100).unwrap();
    }
    drop(memory);
    drop(app);
    let (mut ro, _) = open(&rig, scope(Mode::ReadOnly, None), Limits::default());
    let names = tool_names(&mut ro);
    assert!(names.iter().any(|n| n == "laws"));
    assert!(!names.iter().any(|n| n == "laws_and_truths"), "the old name is an alias, not listed twice");
    let own = text(&ask(&mut ro, call_json("laws", json!({}))));
    assert!(own.contains("law of the root"), "the inherited law is read: {own}");
    assert!(own.contains("law of the garden"), "a parent folder reads the laws of its children: {own}");
    assert!(!own.contains("law of projects"), "an unrelated branch is not read: {own}");
    let below = text(&ask(&mut ro, call_json("laws", json!({ "space": "garden" }))));
    assert!(below.contains("law of the root") && below.contains("law of the garden"), "{below}");
    let legacy = text(&ask(&mut ro, call_json("laws_and_truths", json!({}))));
    assert_eq!(legacy, own, "the former tool name keeps working during the transition");
    refused_with(&ask(&mut ro, call_json("laws", json!({ "space": "projects" }))), "outside_perimeter");
}

#[test]
fn laws_and_truths_include_the_roles_worn_by_the_folder_asked_about() {
    use arcula_core::laws::{create_item, ItemKind, NewItem, Tree};
    let rig = rig();
    let store = Store::open(&rig.db).unwrap();
    let app = arcula_server::app_at(store, false, rig.db.clone());
    let mut memory = app.memory("alice").unwrap();
    space(&mut memory, "roles", Some("root"));
    space(&mut memory, "gardener", Some("roles"));
    let state = memory.state().unwrap();
    let parents = [("root", None), ("roles", Some("root")), ("gardener", Some("roles")), ("house", Some("root")), ("garden", Some("house"))]
        .map(|(name, parent)| (name.to_string(), parent.map(str::to_string)))
        .into();
    let tree = Tree::new(parents, Some("root"));
    let new = NewItem { kind: Some(ItemKind::Law), text: "law of the gardener".into(), ..NewItem::default() };
    create_item(&mut memory, &state, &tree, "alice", "gardener", &new, "test", 100).unwrap();
    memory.bot_settings_set_roles("alice", "garden", Some(&["gardener".to_string()]), 100).unwrap();
    drop(memory);
    drop(app);
    let (mut ro, _) = open(&rig, scope(Mode::ReadOnly, None), Limits::default());
    let worn = text(&ask(&mut ro, call_json("laws_and_truths", json!({ "space": "garden" }))));
    assert!(worn.contains("law of the gardener"), "the law of the worn role is read: {worn}");
    let own = text(&ask(&mut ro, call_json("laws_and_truths", json!({}))));
    assert!(!own.contains("law of the gardener"), "a folder that does not wear the role: {own}");
}

#[test]
fn a_request_beyond_the_folder_is_filed_in_the_general_folder_without_reading_it() {
    let rig = rig();
    let (mut memory, _) = open(&rig, scope(Mode::ReadWrite, None), Limits::default());
    assert!(tool_names(&mut memory).iter().any(|n| n == "handoff"));
    let reply = ask(&mut memory, call_json("handoff", json!({ "title": "new project", "text": "please start it", "for_whom": "manager" })));
    assert_ne!(reply["result"]["isError"], json!(true), "{reply}");
    let filed: Value = serde_json::from_str(&text(&reply)).unwrap();
    assert_eq!(filed["filed"]["folder"], "root");
    let ticket = filed["filed"]["ticket"].as_str().unwrap();
    // The bot of `house` has `root` as direct parent; a grandchild of the general folder reads nothing of it.
    let mut below = scope(Mode::ReadWrite, None);
    below.space = "garden".into();
    below.session = "sess-2".into();
    let (mut garden, _) = open(&rig, below, Limits::default());
    let reply = ask(&mut garden, call_json("handoff", json!({ "title": "another", "text": "x" })));
    assert_ne!(reply["result"]["isError"], json!(true), "{reply}");
    let reply = ask(&mut garden, call_json("ticket_get", json!({ "ticket": ticket })));
    assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
    // Read only sessions cannot file, and an empty request is refused.
    let mut ro = scope(Mode::ReadOnly, None);
    ro.session = "sess-3".into();
    let (mut reader, _) = open(&rig, ro, Limits::default());
    refused_with(&ask(&mut reader, call_json("handoff", json!({ "title": "a", "text": "b" }))), "tool_not_allowed");
    refused_with(&ask(&mut memory, call_json("handoff", json!({ "title": "  ", "text": "b" }))), "invalid");
}
