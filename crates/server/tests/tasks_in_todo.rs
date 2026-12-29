// SPDX-License-Identifier: AGPL-3.0-only
//! Cards show up in the two tools other assistants already read:
//! `todo` and `start`. A card and a task mean the same thing there, in both directions.
#[path = "common/scratch.rs"]
mod scratch;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn tool(app: &axum::Router, key: &str, name: &str, args: Value) -> (bool, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                            "params": { "name": name, "arguments": args } })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let text = value["result"]["content"][0]["text"].as_str().unwrap();
    (
        value["result"]["isError"].as_bool().unwrap_or(false),
        serde_json::from_str(text).unwrap_or(Value::Null),
    )
}

async fn setup() -> (axum::Router, String) {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let (key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    (scratch::keep(arcula_server::router_at(store, false, path), guard), key)
}

async fn ok(app: &axum::Router, key: &str, name: &str, args: Value) -> Value {
    let (err, value) = tool(app, key, name, args).await;
    assert!(!err, "{name} failed: {value}");
    value
}

/// Task identifiers seen in the `todo` list.
fn todo_tasks(value: &Value) -> Vec<String> {
    let mut ids: Vec<String> = value["todo"]
        .as_array()
        .expect("todo: a list")
        .iter()
        .filter(|item| item["kind"] == "tache")
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect();
    ids.sort();
    ids
}

fn start_tasks(value: &Value) -> Vec<String> {
    let mut ids: Vec<String> = value["tasks"]
        .as_array()
        .unwrap_or_else(|| panic!("start: a task list, got {value}"))
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn a_created_card_is_read_in_todo_and_in_start() {
    let (app, key) = setup().await;
    ok(&app, &key, "space_create", json!({ "name": "jardin", "label": "Jardin" })).await;
    // An ordinary todo note, to check that both kinds coexist.
    ok(
        &app,
        &key,
        "memory_write",
        json!({
            "space": "jardin",
            "title": "Le travail du jardin",
            "body": "- [ ] tailler la haie",
            "tags": ["todo"],
            "pinned": true
        }),
    )
    .await;
    let added = ok(
        &app,
        &key,
        "card_add",
        json!({ "space": "jardin", "title": "Sortir les pots", "due": "2026-12-28" }),
    )
    .await;
    let card_id = added["ids"][0].as_str().unwrap().to_string();

    let todo = ok(&app, &key, "todo", json!({ "space": "jardin" })).await;
    let seen = todo_tasks(&todo);
    assert_eq!(seen, vec![card_id.clone()], "the card must be read in todo: {todo}");
    let item = todo["todo"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == card_id.as_str())
        .unwrap();
    assert_eq!(item["title"], "Sortir les pots", "{item}");
    assert_eq!(item["state"], "a_faire", "{item}");
    assert_eq!(item["due"], "2026-12-28", "{item}");
    assert_eq!(todo["notes"], 1, "the todo note stays counted separately: {todo}");
    assert_eq!(todo["taches"], 1, "{todo}");
    assert_eq!(todo["count"], 2, "{todo}");

    let start = ok(&app, &key, "start", json!({})).await;
    assert_eq!(start["space"], "jardin", "{start}");
    assert_eq!(start_tasks(&start), vec![card_id], "the same card in start: {start}");
}

#[tokio::test]
async fn a_long_todo_text_comes_whole_only_with_full() {
    let (app, key) = setup().await;
    ok(&app, &key, "space_create", json!({ "name": "jardin", "label": "Jardin" })).await;
    let body = format!("# Travaux\n\n{}", "point à faire ".repeat(100));
    let note = ok(
        &app,
        &key,
        "memory_write",
        json!({ "space": "jardin", "title": "Travaux", "body": body, "tags": ["todo"], "pinned": true }),
    )
    .await;
    let id = note["note"]["id"].as_str().unwrap().to_string();
    let short = ok(&app, &key, "todo", json!({ "space": "jardin" })).await;
    let item = short["todo"].as_array().unwrap().iter().find(|item| item["id"] == id.as_str()).unwrap();
    assert_eq!(item["title"], "Travaux");
    assert_eq!(item["body"].as_str().unwrap().chars().count(), 500);
    assert_eq!(item["truncated"], true);
    let full = ok(&app, &key, "todo", json!({ "space": "jardin", "full": true })).await;
    let whole = full["todo"].as_array().unwrap().iter().find(|item| item["id"] == id.as_str()).unwrap();
    assert_eq!(whole["body"], body);
    assert!(whole.get("truncated").is_none());
}

#[tokio::test]
async fn a_checked_card_leaves_both_lists_and_returns_when_reopened() {
    let (app, key) = setup().await;
    ok(&app, &key, "space_create", json!({ "name": "jardin", "label": "Jardin" })).await;
    let added = ok(&app, &key, "card_add", json!({ "space": "jardin", "title": "Rentrer l'arrosoir" })).await;
    let card_id = added["ids"][0].as_str().unwrap().to_string();

    let claim = ok(&app, &key, "card_claim", json!({ "id": card_id })).await;
    let token = claim["token"].clone();
    ok(
        &app,
        &key,
        "card_move",
        json!({ "id": card_id, "to": "fait", "result": "Rentré", "token": token }),
    )
    .await;

    let todo = ok(&app, &key, "todo", json!({ "space": "jardin" })).await;
    assert!(todo_tasks(&todo).is_empty(), "a finished card leaves todo: {todo}");
    assert_eq!(todo["taches"], 0, "{todo}");
    let start = ok(&app, &key, "start", json!({})).await;
    assert!(start_tasks(&start).is_empty(), "a finished card leaves start: {start}");
    let read = ok(&app, &key, "card_read", json!({ "id": card_id })).await;
    assert_eq!(read["state"], "fait", "the card itself keeps its state: {read}");

    ok(&app, &key, "card_move", json!({ "id": card_id, "to": "a_faire" })).await;
    let todo = ok(&app, &key, "todo", json!({ "space": "jardin" })).await;
    assert_eq!(todo_tasks(&todo), vec![card_id.clone()], "reopened, it comes back: {todo}");
    let start = ok(&app, &key, "start", json!({})).await;
    assert_eq!(start_tasks(&start), vec![card_id], "and in start too: {start}");
}

/// What an assistant already reading `todo` sees change: extra cards, nothing else.
/// Counts stay consistent with the list, and no key appears without being announced.
#[tokio::test]
async fn a_reader_sees_only_extra_cards() {
    let (app, key) = setup().await;
    ok(&app, &key, "space_create", json!({ "name": "jardin", "label": "Jardin" })).await;
    let empty = ok(&app, &key, "todo", json!({ "space": "jardin" })).await;
    // The previous keys, plus `taches`. Nothing else: an addition, never a removal.
    let mut keys: Vec<&str> = empty.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["count", "notes", "space", "taches", "todo"], "{empty}");
    assert_eq!(empty["count"], 0, "empty list: {empty}");
    assert!(empty["todo"].as_array().is_some_and(Vec::is_empty), "{empty}");

    ok(&app, &key, "card_add", json!({ "space": "jardin", "title": "Tailler la haie" })).await;
    ok(&app, &key, "card_add", json!({ "space": "jardin", "title": "Rentrer les outils" })).await;
    let full_todo = ok(&app, &key, "todo", json!({ "space": "jardin" })).await;
    // The previous invariant still holds: the count is the list length.
    let list = full_todo["todo"].as_array().map(Vec::len).unwrap_or(0);
    assert_eq!(full_todo["count"].as_u64(), Some(list as u64), "{full_todo}");
    // And the two announced numbers explain the total without contradicting it.
    let note_count = full_todo["notes"].as_u64().unwrap_or(0);
    let card_count = full_todo["taches"].as_u64().unwrap_or(0);
    assert_eq!(note_count + card_count, list as u64, "{full_todo}");
    assert_eq!(card_count, 2, "{full_todo}");
    assert_eq!(note_count, 0, "no note here: {full_todo}");

    // `start` gains `tasks`; its other previous fields are still there.
    let start = ok(&app, &key, "start", json!({})).await;
    for key in ["rights", "todo", "instructions", "journal", "for_agent", "tasks", "space"] {
        assert!(start.get(key).is_some(), "field {key} missing: {start}");
    }
    assert_eq!(start_tasks(&start).len(), 2, "{start}");
}
