// SPDX-License-Identifier: AGPL-3.0-only
//! The command list (ADR 0002 §4) on invented data: off by default, one perimeter for both
//! transports, laws inherited and never weakened.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::PathBuf;

use arcula_core::Store;
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

struct World {
    _dir: tempfile::TempDir,
    path: PathBuf,
    app: axum::Router,
    admin: String,
    /// Read and write in `inside` only.
    limited: String,
    deposit: String,
    reader: String,
    /// A health key of `vitals`.
    health: String,
    /// Memory key of the whole account, with a write right.
    writer: String,
    /// Admin key that only reads.
    reading_admin: String,
    /// Token of a health app of `vitals` the person gave the `entries` right.
    register_app: String,
}

fn world(command_api: bool) -> World {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let admin = store.create_key("alice", None).unwrap();
    let key = |label: &str, scope: &str, spaces: &str| {
        store.create_key_full("alice", label, scope, None, Some(spaces)).unwrap().0
    };
    let limited = key("limited", "memory", "inside");
    let deposit = key("deposit", "memory", "inside:deposit");
    let reader = key("reader", "memory", "inside:read");
    let health = key("health", "health", "vitals");
    let writer = store.create_key_full("alice", "writer", "memory", None, None).unwrap().0;
    let reading_admin = key("reading admin", "admin", "inside:read,outside:read");
    let client = store.oauth_add_client("app", &["https://example.invalid/back".to_string()], None).unwrap();
    let register_app = store.oauth_issue_token(&client, "alice", "health:vitals entries", "access", 3600).unwrap();
    let mut app = arcula_server::app_at(store, false, path.clone());
    app.command_api = command_api;
    let app = arcula_server::router_with_app(app)
        .layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))));
    World { _dir: dir, path, app, admin, limited, deposit, reader, health, writer, reading_admin, register_app }
}

async fn send(world: &World, method: &str, uri: &str, key: &str, body: Value) -> (u16, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(Body::from(if body.is_null() { String::new() } else { body.to_string() }))
        .unwrap();
    let response = world.app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes))))
}

async fn rpc(world: &World, key: &str, method: &str, params: Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    send(world, "POST", "/mcp", key, body).await.1
}

/// A tool call over MCP: (refused, value).
async fn mcp(world: &World, key: &str, name: &str, arguments: Value) -> (bool, Value) {
    let answer = rpc(world, key, "tools/call", json!({ "name": name, "arguments": arguments })).await;
    let text = answer["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{name}: {answer}"));
    (answer["result"]["isError"] == json!(true), serde_json::from_str(text).unwrap())
}

async fn ok(world: &World, key: &str, name: &str, arguments: Value) -> Value {
    let (refused, value) = mcp(world, key, name, arguments).await;
    assert!(!refused, "{name}: {value}");
    value
}

async fn http(world: &World, key: &str, command: &str, arguments: Value) -> (u16, Value) {
    send(world, "POST", &format!("/api/v1/{command}"), key, arguments).await
}

async fn names(world: &World, key: &str) -> BTreeSet<String> {
    let answer = rpc(world, key, "tools/list", json!({})).await;
    answer["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect()
}

fn set(names: &str) -> BTreeSet<String> {
    names.split_whitespace().map(str::to_string).collect()
}

const COMMANDS: &str = "start folders folder_save recall read remember note_set retire file_put file_get \
    base_list base_rows base_create base_add base_update tasks task_save task_claim task_comment";
const HEALTH: &str = "health_ingest health_day health_statuses health_status_set \
    health_entry_add health_entry_list health_entry_cancel";
/// What a health key lists, as today.
const HEALTH_KEY: &str = "health_ingest health_targets health_status health_raw_put health_symptoms health_statuses \
    health_moods health_measures health_workouts health_food whoami spaces_list";

/// Marker of everything the limited keys must never see.
const HIDDEN: &str = "zzhidden";

struct Outside {
    note: String,
    base: String,
    row: String,
    file: String,
    card: String,
    law: String,
    entry: String,
}

/// A folder outside every limited grant, holding one object of each kind.
async fn outside(world: &World) -> Outside {
    let a = &world.admin;
    for name in ["inside", "outside", "vitals"] {
        ok(world, a, "folder_save", json!({ "name": name, "label": name })).await;
    }
    let note = ok(world, a, "remember", json!({ "space": "outside", "text": format!("{HIDDEN} note\nbody"), "tags": ["etat", "todo"] })).await;
    let note = note["fact"]["id"].as_str().unwrap().to_string();
    ok(world, a, "folder_save", json!({ "alias": "far-note", "id": note })).await;
    let table = ok(world, a, "base_create", json!({ "space": "outside", "name": "farbase", "columns": [{ "name": "word", "kind": "text" }] })).await;
    let base = table["id"].as_str().unwrap().to_string();
    let rows = ok(world, a, "base_add", json!({ "base": base, "rows": [{ "values": { "word": format!("{HIDDEN} row") } }] })).await;
    let row = rows[0]["row"]["id"].as_str().unwrap().to_string();
    let file = ok(world, a, "file_put", json!({ "space": "outside", "name": format!("{HIDDEN}.txt"), "base64": "enpoaWRkZW4=" })).await;
    let file = file["id"].as_str().or_else(|| file["file"]["id"].as_str()).unwrap().to_string();
    let card = ok(world, a, "task_save", json!({ "space": "outside", "title": format!("{HIDDEN} task") })).await;
    let card = card["ids"][0].as_str().unwrap().to_string();
    let law = ok(world, a, "remember", json!({ "space": "outside", "kind": "law", "text": format!("{HIDDEN} law") })).await;
    let law = law["id"].as_str().unwrap().to_string();
    let entry = ok(world, a, "folder_save", json!({ "space": "outside", "similar": "refuse", "reason": "invented reason" })).await;
    let entry = entry["entry"].as_str().unwrap_or("none").to_string();
    Outside { note, base, row, file, card, law, entry }
}

/// One attempt per way of reaching the outside folder, by command name and by older name.
fn probes(o: &Outside) -> Vec<(&'static str, Value)> {
    let (note, base, row, file, card, law) = (&o.note, &o.base, &o.row, &o.file, &o.card, &o.law);
    let short = |id: &str| id.chars().take(10).collect::<String>();
    vec![
        ("start", json!({})),
        ("start", json!({ "show": "access" })),
        ("start", json!({ "show": "help" })),
        ("folders", json!({})),
        ("folders", json!({ "parent": "outside" })),
        ("folders", json!({ "show": "stats", "space": "outside" })),
        ("folders", json!({ "show": "rules" })),
        ("folders", json!({ "dashboard": file })),
        ("folders", json!({ "show": "dashboards" })),
        ("folder_save", json!({ "name": "outside", "label": "Taken" })),
        ("folder_save", json!({ "name": "outside", "parent": "inside" })),
        ("folder_save", json!({ "name": "inside", "parent": "outside" })),
        ("folder_save", json!({ "name": "newchild", "label": "New", "parent": "outside" })),
        ("folder_save", json!({ "alias": "far-note", "remove": true })),
        ("folder_save", json!({ "alias": "far-note", "id": note })),
        ("folder_save", json!({ "alias": "mine", "id": note })),
        ("folder_save", json!({ "journal_alias": "far", "space": "outside" })),
        ("folder_save", json!({ "space": "outside", "mode": "warn", "reason": "invented reason" })),
        ("folder_save", json!({ "undo": o.entry, "reason": "invented reason" })),
        ("space_retire", json!({ "space": "outside" })),
        ("spaces_list", json!({})),
        ("recall", json!({ "query": HIDDEN })),
        ("recall", json!({ "query": "body", "space": "outside" })),
        ("recall", json!({})),
        ("recall", json!({ "space": "outside" })),
        ("recall", json!({ "show": "tags", "space": "outside" })),
        ("recall", json!({ "show": "tags" })),
        ("review", json!({ "space": "outside" })),
        ("memory_search", json!({ "query": HIDDEN })),
        ("memory_search", json!({ "query": "body", "space": "outside" })),
        ("memory_read", json!({ "space": "outside", "note_id": note })),
        ("memory_write", json!({ "space": "outside", "title": "x", "note_id": note })),
        ("memory_retract", json!({ "space": "outside", "note_id": note })),
        ("read", json!({ "id": note })),
        ("read", json!({ "id": short(note) })),
        ("read", json!({ "id": "@far-note" })),
        ("read", json!({ "id": note, "history": true })),
        ("read", json!({ "space": "outside" })),
        ("read", json!({ "journal": true })),
        ("remember", json!({ "space": "outside", "text": "intrusion\nbody" })),
        ("remember", json!({ "space": "inside", "text": "copied intrusion\nbody", "also_in": ["outside"] })),
        ("remember", json!({ "space": "inside", "text": "row intrusion\nbody", "row": { "base": base, "values": { "word": "x" } } })),
        ("remember", json!({ "space": "inside", "text": "rows intrusion\nbody", "rows": [{ "base": base, "values": { "word": "x" } }] })),
        ("remember", json!({ "id": note, "text": "intrusion\nbody", "reason": "invented" })),
        ("remember", json!({ "space": "outside", "notes": [{ "text": "intrusion" }] })),
        ("remember", json!({ "space": "inside", "notes": [{ "text": "intrusion two", "also_in": ["outside"] }] })),
        ("remember", json!({ "journal": true, "text": "intrusion" })),
        ("remember", json!({ "space": "outside", "kind": "law", "text": "intrusion" })),
        ("remember", json!({ "space": "outside", "kind": "truth", "id": law, "text": "intrusion" })),
        ("supersede", json!({ "id": note, "text": "intrusion", "reason": "invented" })),
        ("note_set", json!({ "id": note, "pinned": true })),
        ("note_set", json!({ "id": note, "tags": ["intrusion"] })),
        ("note_set", json!({ "id": note, "confirm": true })),
        ("note_set", json!({ "id": note, "to_space": "inside" })),
        ("note_set", json!({ "ids": [note], "to_space": "inside" })),
        ("retire", json!({ "id": note, "reason": "invented" })),
        ("retire", json!({ "id": note, "restore": true })),
        ("retire", json!({ "id": row, "kind": "row", "reason": "invented" })),
        ("retire", json!({ "id": base, "kind": "table", "reason": "invented" })),
        ("retire", json!({ "id": "farbase", "kind": "table", "reason": "invented" })),
        ("retire", json!({ "id": file, "kind": "file", "reason": "invented" })),
        ("retire", json!({ "id": "outside", "kind": "folder" })),
        ("retire", json!({ "id": card, "kind": "task", "reason": "invented" })),
        ("retire", json!({ "id": law, "kind": "law", "space": "outside", "reason": "invented" })),
        ("retire", json!({ "id": law, "kind": "law", "space": "inside", "reason": "invented" })),
        ("file_put", json!({ "space": "outside", "name": "intrusion.txt", "base64": "eA==" })),
        ("file_get", json!({ "id": file })),
        ("file_get", json!({ "id": short(file) })),
        ("file_get", json!({})),
        ("file_get", json!({ "space": "outside" })),
        ("base_list", json!({})),
        ("base_list", json!({ "space": "outside" })),
        ("base_list", json!({ "base": base })),
        ("base_list", json!({ "base": "farbase" })),
        ("base_rows", json!({ "base": base })),
        ("base_rows", json!({ "base": "farbase" })),
        ("base_create", json!({ "space": "outside", "name": "intrusion", "columns": [{ "name": "a", "kind": "text" }] })),
        ("base_create", json!({ "space": "outside", "name": "view", "source": "farbase", "group_by": "word" })),
        ("base_add", json!({ "base": base, "rows": [{ "values": { "word": "intrusion" } }] })),
        ("base_add", json!({ "base": "farbase", "rows": [{ "values": { "word": "intrusion" } }] })),
        ("base_update", json!({ "row": row, "values": { "word": "intrusion" }, "reason": "invented" })),
        ("base_retire", json!({ "row": short(row), "reason": "invented" })),
        ("base_drop", json!({ "base": base, "reason": "invented" })),
        ("tasks", json!({})),
        ("tasks", json!({ "space": "outside" })),
        ("tasks", json!({ "id": card })),
        ("tasks", json!({ "next": true })),
        ("tasks", json!({ "todo": true, "space": "outside" })),
        ("task_save", json!({ "space": "outside", "title": "intrusion" })),
        ("task_save", json!({ "space": "inside", "title": "waits outside", "depends_on": [card] })),
        ("task_save", json!({ "space": "inside", "cards": [{ "title": "waits outside", "depends_on": [card] }] })),
        ("task_save", json!({ "id": card, "state": "fait", "result": "intrusion" })),
        ("task_save", json!({ "id": card, "blocked": "intrusion" })),
        ("task_save", json!({ "id": card, "unblock": true })),
        ("task_save", json!({ "id": card, "assignee": "intrusion" })),
        ("task_claim", json!({ "id": card })),
        ("task_claim", json!({ "id": card, "action": "renew", "token": "x" })),
        ("task_claim", json!({ "id": card, "action": "release", "token": "x" })),
        ("task_comment", json!({ "id": card, "text": "intrusion" })),
        ("health_ingest", json!({ "space": "outside", "source": "app", "records": [{ "kind": "vitals_day", "id": "2026-01-02", "data": { "date": "2026-01-02", "steps": 1 } }] })),
        ("health_ingest_notes", json!({ "from_space": "outside", "source": "app" })),
        ("health_day", json!({ "space": "outside" })),
        ("health_statuses", json!({ "space": "outside" })),
        ("health_status", json!({ "space": "outside" })),
        ("health_symptoms", json!({ "space": "outside" })),
        ("health_raw_put", json!({ "space": "outside", "name": "raw.json", "base64": "e30=" })),
        ("health_status_set", json!({ "space": "outside" })),
        ("health_status_end", json!({ "space": "outside", "id": "00000000-0000-4000-8000-000000000009" })),
        ("voice_upload_start", json!({ "space": "outside", "size_bytes": 10 })),
        ("health_moods", json!({ "space": "outside" })),
        ("health_measures", json!({ "space": "outside" })),
        ("health_workouts", json!({ "space": "outside" })),
        ("health_food", json!({ "space": "outside" })),
        ("health_entry_list", json!({ "space": "outside" })),
        ("health_entry_list", json!({})),
        ("health_entry_add", json!({ "space": "outside", "type": "HKQuantityTypeIdentifierBodyMass", "value": 70, "unit": "kg", "start": "2026-01-02" })),
        ("health_entry_add", json!({ "space": "inside", "type": "HKQuantityTypeIdentifierBodyMass", "value": 71, "unit": "kg", "start": "2026-01-02", "note_id": note })),
        ("health_entry_cancel", json!({ "space": "outside", "id": "11111111-0000-4000-8000-000000000001" })),
        ("health_entry_state", json!({ "space": "outside", "id": "11111111-0000-4000-8000-000000000001", "version": 1, "status": "written" })),
    ]
}

/// Everything a write could change.
async fn snapshot(world: &World) -> Value {
    let events = Store::open(&world.path).unwrap().events().unwrap().len();
    let tasks = ok(world, &world.admin, "tasks", json!({})).await;
    let mut cards = Vec::new();
    for card in tasks["cards"].as_array().unwrap() {
        cards.push(ok(world, &world.admin, "tasks", json!({ "id": card["id"] })).await);
    }
    let rules = ok(world, &world.admin, "folders", json!({ "show": "rules", "history": true })).await;
    json!({ "events": events, "cards": cards, "rules": rules })
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_switch_nothing_changes() {
    let world = world(false);
    let listed = names(&world, &world.admin).await;
    assert!(listed.contains("supersede") && listed.contains("space_create"), "{listed:?}");
    assert!(!listed.contains("folders") && !listed.contains("note_set"));
    assert_eq!(http(&world, &world.admin, "recall", json!({ "query": "x" })).await.0, 404);
    assert_eq!(send(&world, "GET", "/api/v1/commands", &world.admin, Value::Null).await.0, 404);
    let (refused, value) = mcp(&world, &world.admin, "folders", json!({})).await;
    assert!(refused && value["error"]["code"] == "unknown_tool", "{value}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_is_short_and_health_shows_only_where_granted() {
    let world = world(true);
    assert_eq!(names(&world, &world.limited).await, set(COMMANDS));
    assert_eq!(names(&world, &world.health).await, set(HEALTH_KEY));
    assert_eq!(names(&world, &world.register_app).await, set(&format!("{HEALTH_KEY} health_entry_list health_entry_state")));
    // An app signed in with the right to the register is enough to offer the health commands.
    assert_eq!(names(&world, &world.admin).await, set(&format!("{COMMANDS} {HEALTH}")));
    assert_eq!(names(&world, &world.limited).await, set(COMMANDS), "the app reads another folder");
    ok(&world, &world.admin, "folder_save", json!({ "name": "vitals", "label": "Vitals" })).await;
    let records = json!([{ "kind": "vitals_day", "id": "2026-01-01", "data": { "date": "2026-01-01", "steps": 10 } }]);
    ok(&world, &world.health, "health_ingest", json!({ "space": "vitals", "source": "app", "records": records })).await;
    assert_eq!(names(&world, &world.admin).await, set(&format!("{COMMANDS} {HEALTH}")));
    assert_eq!(names(&world, &world.limited).await, set(COMMANDS), "no health folder in reach");
    let (status, listed) = send(&world, "GET", "/api/v1/commands", &world.admin, Value::Null).await;
    assert_eq!(status, 200);
    let listed: BTreeSet<String> =
        listed["commands"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect();
    assert!(listed.is_superset(&set(&format!("{COMMANDS} {HEALTH} keys_list anomalies voice_tasks"))), "{listed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limited_key_cannot_read_or_write_outside_its_folder() {
    let world = world(true);
    let o = outside(&world).await;
    let probes = probes(&o);
    let tried: BTreeSet<String> = probes.iter().filter_map(|(name, args)| arcula_server::api::operation_of(name, args)).collect();
    let untried: Vec<&str> =
        arcula_server::api::targeted_operations().into_iter().filter(|op| !tried.contains(*op)).collect();
    assert!(untried.is_empty(), "no probe for {untried:?}");

    let before = snapshot(&world).await;
    let hidden_ids = [&o.note, &o.base, &o.row, &o.file, &o.card, &o.law];
    let check = |who: &str, name: &str, args: &Value, answer: &Value| {
        let text = answer.to_string();
        // A refusal may repeat what was asked; nothing else may come out.
        let asked = args.to_string();
        assert!(!text.contains(HIDDEN) || asked.contains(HIDDEN), "{who} {name} {args}: {text}");
        assert!(!text.contains("zzhidden note") && !text.contains("zzhidden row") && !text.contains("zzhidden task"), "{who} {name} {args}: {text}");
        assert!(!text.contains("zzhidden law") && !text.contains("zzhidden.txt"), "{who} {name} {args}: {text}");
        for id in hidden_ids {
            assert!(!text.contains(id.as_str()) || asked.contains(&id[..8]), "{who} {name} {args} gives {id}: {text}");
        }
    };
    let keys = [("limited", &world.limited), ("deposit", &world.deposit), ("reader", &world.reader), ("health", &world.health)];
    for (who, key) in keys {
        for (name, args) in &probes {
            // The health key writes in its own folder, which is not the outside one.
            let (_, answer) = mcp(&world, key, name, args.clone()).await;
            check(who, name, args, &answer);
            let (_, answer) = http(&world, key, name, args.clone()).await;
            check(who, name, args, &answer);
        }
    }
    let after = snapshot(&world).await;
    assert_eq!(before["cards"], after["cards"]);
    assert_eq!(before["rules"], after["rules"]);

    // What the limited keys did write is in their own folder, and nowhere else.
    let events = Store::open(&world.path).unwrap().events().unwrap();
    let new = &events[before["events"].as_u64().unwrap() as usize..];
    let strayed: Vec<String> = new
        .iter()
        .filter(|event| !["inside", "journal", "inbox"].contains(&event.space.as_str()))
        .map(|event| format!("{} {:?} {}", event.space, event.kind, event.actor))
        .collect();
    assert!(strayed.is_empty(), "{strayed:?}");
    assert!(new.iter().all(|event| event.space != "journal" && event.space != "inbox"), "no journal grant");

    let note = ok(&world, &world.admin, "read", json!({ "id": "@far-note" })).await;
    assert_eq!(note["id"], json!(o.note));
    assert!(note.to_string().contains("zzhidden note"));
}

#[tokio::test(flavor = "multi_thread")]
async fn each_kind_of_target_is_refused_with_its_own_code() {
    let world = world(true);
    let o = outside(&world).await;
    let cases = [
        ("read", json!({ "id": o.note }), "note_not_found", 404),
        ("base_rows", json!({ "base": o.base }), "base_not_found", 404),
        ("base_update", json!({ "row": o.row, "values": {}, "reason": "x" }), "row_not_found", 404),
        ("file_get", json!({ "id": o.file }), "file_not_found", 404),
        ("tasks", json!({ "id": o.card }), "card_not_found", 404),
        ("recall", json!({ "query": "x", "space": "outside" }), "space_not_allowed", 403),
        ("remember", json!({ "space": "outside", "text": "x" }), "space_not_allowed", 403),
    ];
    for (name, args, code, status) in cases {
        let (refused, answer) = mcp(&world, &world.limited, name, args.clone()).await;
        assert!(refused && answer["error"]["code"] == code, "{name}: {answer}");
        let (got, answer) = http(&world, &world.limited, name, args).await;
        assert_eq!((got, answer["error"]["code"].as_str()), (status, Some(code)), "{name}: {answer}");
    }
    let (status, _) = http(&world, &world.limited, "supersede", json!({})).await;
    assert_eq!(status, 404, "older names are not HTTP commands");
    let (status, _) = http(&world, "not-a-key", "recall", json!({})).await;
    assert_eq!(status, 401);
    // Its own folder stays open.
    let (status, answer) = http(&world, &world.limited, "remember", json!({ "space": "inside", "text": "mine" })).await;
    assert_eq!((status, answer["outcome"].as_str()), (200, Some("created")), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_inherits_laws_it_cannot_remove_or_weaken() {
    let world = world(true);
    let a = &world.admin;
    for (name, parent) in [("assistants", None), ("parent", None), ("inside", Some("parent")), ("apart", None)] {
        ok(&world, a, "folder_save", json!({ "name": name, "label": name, "parent": parent })).await;
    }
    let law = |space: &str, text: &str| json!({ "space": space, "kind": "law", "text": text });
    ok(&world, a, "remember", law("assistants", "general law")).await;
    let above = ok(&world, a, "remember", law("parent", "parent law")).await;
    let above = above["id"].as_str().unwrap().to_string();
    let own = ok(&world, &world.limited, "remember", law("inside", "own law")).await;
    let secret = ok(&world, a, "remember", law("apart", "apart law")).await;

    let texts = |value: &Value| -> Vec<String> {
        value["laws"].as_array().unwrap().iter().map(|item| item["text"].as_str().unwrap().to_string()).collect()
    };
    let all = ok(&world, a, "read", json!({ "space": "inside" })).await;
    assert_eq!(texts(&all), ["general law", "parent law", "own law"]);
    // What else the parent folder holds.
    let note = ok(&world, a, "remember", json!({ "space": "parent", "text": "zzparent note\nbody", "tags": ["instructions", "todo"] })).await;
    let note = note["fact"]["id"].as_str().unwrap().to_string();
    ok(&world, a, "note_set", json!({ "id": note, "pinned": true })).await;
    ok(&world, a, "folder_save", json!({ "alias": "above-note", "id": note })).await;
    let file = ok(&world, a, "file_put", json!({ "space": "parent", "name": "zzparent.txt", "base64": "enpwYXJlbnQ=" })).await;
    let file = file["id"].as_str().or_else(|| file["file"]["id"].as_str()).unwrap().to_string();

    // A key limited to the folder is shown the same list, each item with its folder of origin,
    // by MCP and by HTTP, whatever its grant.
    let origins = |value: &Value| -> Vec<String> {
        value["laws"].as_array().unwrap().iter().map(|item| item["space"].as_str().unwrap().to_string()).collect()
    };
    for key in [&world.limited, &world.reader] {
        let by_mcp = ok(&world, key, "read", json!({ "space": "inside" })).await;
        let (status, by_http) = http(&world, key, "read", json!({ "space": "inside" })).await;
        assert_eq!(status, 200, "{by_http}");
        for seen in [&by_mcp, &by_http] {
            assert_eq!(texts(seen), ["general law", "parent law", "own law"], "{seen}");
            assert_eq!(origins(seen), ["assistants", "parent", "inside"], "{seen}");
            assert!(seen.get("hidden").is_none() && !seen.to_string().contains("zzparent"), "{seen}");
        }
    }
    // Nothing else of the parent opens, and nothing is written there.
    let refused = [
        ("read", json!({ "space": "parent" })),
        ("read", json!({ "id": note })),
        ("read", json!({ "id": "@above-note" })),
        ("read", json!({ "id": note, "history": true })),
        ("read", json!({ "id": above })),
        ("recall", json!({ "space": "parent" })),
        ("file_get", json!({ "id": file })),
        ("file_get", json!({ "space": "parent" })),
        ("base_list", json!({ "space": "parent" })),
        ("base_rows", json!({ "base": "laws-and-truths", "space": "parent" })),
        ("remember", law("parent", "intrusion")),
        ("remember", json!({ "space": "parent", "kind": "law", "id": above, "text": "intrusion" })),
        ("retire", json!({ "id": above, "kind": "law", "space": "parent", "reason": "x" })),
        ("folder_save", json!({ "alias": "above-note", "remove": true })),
    ];
    for (name, args) in &refused[..] {
        if *name == "base_rows" {
            // The tables of its own folder answer; the parent's are not among them.
            let (_, value) = mcp(&world, &world.limited, name, args.clone()).await;
            assert!(!value.to_string().contains("parent law"), "{value}");
            continue;
        }
        let (refusal, value) = mcp(&world, &world.limited, name, args.clone()).await;
        assert!(refusal && !value.to_string().contains("zzparent note"), "{name} {args}: {value}");
        let (status, value) = http(&world, &world.limited, name, args.clone()).await;
        assert!(status >= 400, "{name} {args}: {value}");
    }
    for (name, args) in [("recall", json!({ "query": "zzparent" })), ("start", json!({})), ("file_get", json!({}))] {
        let value = ok(&world, &world.limited, name, args).await;
        assert!(!value.to_string().contains("zzparent note") && !value.to_string().contains("zzparent.txt"), "{name}: {value}");
    }

    // Neither from above, nor by naming its own folder, nor with a deposit or read grant.
    for args in [
        json!({ "kind": "law", "space": "parent", "id": above, "reason": "x" }),
        json!({ "kind": "law", "space": "inside", "id": above, "reason": "x" }),
    ] {
        assert!(mcp(&world, &world.limited, "retire", args).await.0);
    }
    assert!(mcp(&world, &world.limited, "remember", json!({ "space": "inside", "kind": "law", "id": above, "text": "weaker" })).await.0);
    for key in [&world.deposit, &world.reader] {
        assert!(mcp(&world, key, "remember", law("inside", "no grant")).await.0);
        assert!(mcp(&world, key, "retire", json!({ "kind": "law", "space": "inside", "id": own["id"], "reason": "x" })).await.0);
    }
    // Table tools on the laws of its folder: an exception sets an inherited law aside for this
    // folder, and a link does not bring in what the key cannot read.
    let bases = ok(&world, &world.limited, "base_list", json!({ "space": "inside" })).await;
    let table = bases[0]["id"].as_str().unwrap();
    let rows = json!([
        { "values": { "kind": "exception", "text": "no", "ref_space": "parent", "ref_item": above } },
        { "values": { "kind": "link", "ref_space": "apart", "ref_item": secret["id"] } },
    ]);
    ok(&world, &world.limited, "base_add", json!({ "base": table, "rows": rows })).await;
    let after = ok(&world, &world.limited, "read", json!({ "space": "inside" })).await;
    assert_eq!(texts(&after), ["general law", "own law"], "{after}");
    assert_eq!(after["hidden"], json!(1), "{after}");
    let all = ok(&world, a, "read", json!({ "space": "inside" })).await;
    assert!(!texts(&all).contains(&"parent law".to_string()), "{all}");

    ok(&world, a, "remember", json!({ "space": "parent", "kind": "law", "id": above, "text": "parent law, edited" })).await;
    ok(&world, a, "retire", json!({ "kind": "law", "space": "inside", "id": own["id"], "reason": "done" })).await;
    let all = ok(&world, a, "read", json!({ "space": "inside" })).await;
    assert!(!texts(&all).contains(&"parent law, edited".to_string()) && !texts(&all).contains(&"own law".to_string()), "{all}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_merged_commands_run_what_they_replace() {
    let world = world(true);
    let key = &world.limited;
    ok(&world, &world.admin, "folder_save", json!({ "name": "inside", "label": "Inside" })).await;
    let first = ok(&world, key, "remember", json!({ "space": "inside", "text": "Fact\nfirst" })).await;
    let id = first["fact"]["id"].as_str().unwrap();
    let second = ok(&world, key, "remember", json!({ "id": id, "text": "Fact\nsecond", "reason": "newer" })).await;
    assert_eq!(second["outcome"], "superseded");
    let id = second["fact"]["id"].as_str().unwrap();
    ok(&world, key, "note_set", json!({ "id": id, "pinned": true })).await;
    ok(&world, key, "note_set", json!({ "id": id, "tags": ["topic"] })).await;
    let read = ok(&world, key, "read", json!({ "id": id })).await;
    assert_eq!((read["pinned"].as_bool(), read["tags"][0].as_str()), (Some(true), Some("topic")));
    let listed = ok(&world, key, "recall", json!({ "space": "inside" })).await;
    assert_eq!(listed["items"].as_array().or(listed.as_array()).map(Vec::len), Some(1), "{listed}");
    assert!(mcp(&world, key, "note_set", json!({ "id": id, "pinned": false, "tags": [] })).await.0, "one change at a time");
    ok(&world, key, "retire", json!({ "id": id, "reason": "done" })).await;
    ok(&world, key, "retire", json!({ "id": id, "restore": true })).await;

    let made = ok(&world, key, "task_save", json!({ "space": "inside", "title": "Task" })).await;
    let card = made["ids"][0].as_str().unwrap();
    let held = ok(&world, key, "task_claim", json!({ "id": card })).await;
    let token = held["token"].as_str().unwrap();
    ok(&world, key, "task_comment", json!({ "id": card, "text": "note" })).await;
    ok(&world, key, "task_save", json!({ "id": card, "assignee": "someone", "token": token })).await;
    ok(&world, key, "task_save", json!({ "id": card, "state": "fait", "result": "done", "token": token })).await;
    let task = ok(&world, key, "tasks", json!({ "id": card })).await;
    assert_eq!(task["result"], "done", "{task}");

    let (status, answer) = http(&world, key, "start", json!({ "show": "whoami" })).await;
    assert_eq!((status, answer["account"].as_str()), (200, Some("alice")), "{answer}");
    let (status, answer) = http(&world, key, "keys_list", json!({})).await;
    assert_eq!((status, answer["error"]["code"].as_str()), (403, Some("admin_scope_required")), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_key_writing_the_whole_account_changes_aliases_through_the_commands() {
    let world = world(true);
    let a = &world.admin;
    let mut ids = Vec::new();
    for name in ["inside", "outside"] {
        ok(&world, a, "folder_save", json!({ "name": name, "label": name })).await;
        let written = ok(&world, a, "remember", json!({ "space": name, "text": format!("Rules kept in {name}") })).await;
        ids.push(written["fact"]["id"].as_str().unwrap().to_string());
    }
    let (inside, outside) = (&ids[0], &ids[1]);
    ok(&world, a, "folder_save", json!({ "alias": "house-rules", "id": outside })).await;

    let changes = [
        ("folder_save", json!({ "alias": "house-rules", "id": inside })),
        ("folder_save", json!({ "alias": "house-rules", "remove": true })),
        ("alias_set", json!({ "name": "new-name", "id": inside })),
        ("folder_save", json!({ "journal_alias": "work", "space": "inside" })),
    ];
    for key in [&world.limited, &world.deposit, &world.reader, &world.reading_admin] {
        for (name, args) in &changes {
            // The older name is answered over MCP only.
            let (refused, value) = mcp(&world, key, name, args.clone()).await;
            let code = value["error"]["code"].as_str().unwrap_or("");
            assert!(refused && matches!(code, "space_not_allowed" | "admin_scope_required"), "{name} {args}: {value}");
            let (status, value) = http(&world, key, name, args.clone()).await;
            assert!(status >= 400, "{name} {args}: {value}");
        }
    }
    let followed = ok(&world, a, "read", json!({ "id": "@house-rules" })).await;
    assert!(followed.to_string().contains("Rules kept in outside"), "{followed}");
    assert!(mcp(&world, a, "read", json!({ "id": "@new-name" })).await.0);

    ok(&world, &world.writer, "folder_save", json!({ "alias": "house-rules", "id": inside })).await;
    let followed = ok(&world, a, "read", json!({ "id": "@house-rules" })).await;
    assert!(followed.to_string().contains("Rules kept in inside"), "{followed}");
    ok(&world, &world.writer, "folder_save", json!({ "alias": "house-rules", "remove": true })).await;
    assert!(mcp(&world, a, "read", json!({ "id": "@house-rules" })).await.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_register_and_the_noted_reads_keep_their_rights() {
    let world = world(true);
    let a = &world.admin;
    for name in ["inside", "vitals"] {
        ok(&world, a, "folder_save", json!({ "name": name, "label": name })).await;
    }
    let weight = json!({ "space": "vitals", "type": "HKQuantityTypeIdentifierBodyMass", "value": 70, "unit": "kg", "start": "2026-01-02" });
    let added = ok(&world, a, "health_entry_add", weight.clone()).await;
    assert_eq!(added["outcome"], "created", "{added}");
    let id = added["id"].as_str().unwrap().to_string();

    // The app with the right reads and reports, in its own folder; a plain health key does neither.
    let (status, listed) = http(&world, &world.register_app, "health_entry_list", json!({})).await;
    assert_eq!((status, listed["total"].as_u64()), (200, Some(1)), "{listed}");
    let report = json!({ "id": id, "version": 1, "status": "written" });
    let reported = ok(&world, &world.register_app, "health_entry_state", report.clone()).await;
    assert_eq!(reported["entry"]["status"], "written", "{reported}");
    for (name, args) in [("health_entry_list", json!({})), ("health_entry_state", report), ("health_entry_add", weight.clone())] {
        let (refused, value) = mcp(&world, &world.health, name, args.clone()).await;
        assert!(refused && value["error"]["code"] == "unknown_tool", "{name}: {value}");
        assert_eq!(http(&world, &world.health, name, args).await.0, 404);
    }
    assert!(mcp(&world, &world.register_app, "health_entry_add", weight.clone()).await.0);

    // The noted reads are the health keys'.
    for name in ["health_moods", "health_measures", "health_workouts", "health_food"] {
        let (status, value) = http(&world, &world.health, name, json!({})).await;
        assert_eq!((status, value["space"].as_str()), (200, Some("vitals")), "{name}: {value}");
        assert!(mcp(&world, &world.health, name, json!({ "space": "inside" })).await.0, "{name}");
        assert!(mcp(&world, &world.limited, name, json!({ "space": "inside" })).await.0, "{name}");
    }

    // An assistant limited to a folder writes the register there only, with a write grant.
    let mut inside = weight.clone();
    inside["space"] = json!("inside");
    assert_eq!(ok(&world, &world.limited, "health_entry_add", inside.clone()).await["outcome"], "created");
    for key in [&world.deposit, &world.reader] {
        for (name, args) in [("health_entry_add", inside.clone()), ("health_entry_list", json!({ "space": "inside" }))] {
            assert!(mcp(&world, key, name, args).await.0, "{name}");
        }
    }
    let (status, value) = http(&world, &world.limited, "health_entry_list", json!({ "space": "vitals" })).await;
    assert_eq!((status, value["error"]["code"].as_str()), (403, Some("space_not_allowed")), "{value}");
    assert!(mcp(&world, &world.limited, "health_entry_cancel", json!({ "space": "vitals", "id": id })).await.0);
}
