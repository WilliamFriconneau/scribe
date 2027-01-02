// SPDX-License-Identifier: AGPL-3.0-only
//! Laws routes of the bots API: inheritance from the general folder, the rules a folder
//! cannot break, links, exceptions, legacy notes, import, perimeter and lazy bots. A throwaway
//! instance with invented data.
#![cfg(feature = "bots")]

use std::net::SocketAddr;

use arcula_core::{EventKind, Store};
use arcula_server::bots::Runtime;
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Method, Request};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

const HOST: &str = "scribe.test";

struct Rig {
    _dir: tempfile::TempDir,
    app: arcula_server::App,
    alice: String,
    bob: String,
}

struct Reply {
    status: u16,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not json: {}", self.body))
    }
    fn code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap_or("").to_string()
    }
}

fn space(store: &mut Store, account: &str, name: &str, parent: Option<&str>) {
    store.append(account, name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    store.append(account, name, EventKind::SpaceLabeled, "test", json!({ "label": name, "parent": parent })).unwrap();
}

/// alice: root > house > garden, root > projects. bob: secret.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bob", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let alice = store.create_session("alice", 3600).unwrap();
    let bob = store.create_session("bob", 3600).unwrap();
    let app = arcula_server::app_at(store, false, path);
    let mut memory = app.memory("alice").unwrap();
    for (name, parent) in [("assistants", None), ("harness", Some("assistants")), ("root", None), ("house", Some("root")), ("garden", Some("house")), ("projects", Some("root"))] {
        space(&mut memory, "alice", name, parent);
    }
    drop(memory);
    let mut memory = app.memory("bob").unwrap();
    space(&mut memory, "bob", "secret", None);
    drop(memory);
    Rig { _dir: dir, app, alice, bob }
}

fn router(rig: &Rig) -> axum::Router {
    arcula_server::router_with_bots(rig.app.clone(), Runtime::session())
        .layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))))
}

async fn call(app: &axum::Router, method: &str, path: &str, headers: &[(&str, &str)], body: Option<Value>) -> Reply {
    let mut request = Request::builder().method(Method::from_bytes(method.as_bytes()).unwrap()).uri(path);
    if !headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("host")) {
        request = request.header("host", HOST);
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let body = match body {
        Some(value) => Body::from(value.to_string()),
        None => Body::empty(),
    };
    let response = app.clone().oneshot(request.body(body).unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply { status, body: String::from_utf8_lossy(&bytes).to_string() }
}

/// A call of the signed-in person, as the front-end makes it.
async fn as_person(app: &axum::Router, session: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
    let cookie = format!("arcula_session={session}; arcula_csrf=csrf-value");
    let headers = [("cookie", cookie.as_str()), ("origin", "https://scribe.test"), ("x-csrf-token", "csrf-value"), ("content-type", "application/json")];
    call(app, method, path, &headers, body).await
}


fn laws(space: &str, rest: &str) -> String {
    format!("/api/bots/v1/spaces/{space}/laws{rest}")
}

async fn add(app: &axum::Router, rig: &Rig, space: &str, kind: &str, text: &str) -> String {
    let reply = as_person(app, &rig.alice, "POST", &laws(space, "/items"), Some(json!({ "kind": kind, "text": text }))).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    reply.json()["item"]["id"].as_str().unwrap().to_string()
}

async fn effective(app: &axum::Router, rig: &Rig, space: &str) -> Value {
    let reply = as_person(app, &rig.alice, "GET", &laws(space, ""), None).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()
}

fn texts(view: &Value, list: &str) -> Vec<String> {
    view["effective"][list].as_array().unwrap().iter().map(|e| e["text"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn the_tree_gives_every_folder_a_bot_and_names_the_general_folder() {
    let rig = rig();
    let app = router(&rig);
    let reply = as_person(&app, &rig.alice, "GET", "/api/bots/v1/tree", None).await;
    assert_eq!(reply.status, 200);
    let body = reply.json();
    assert_eq!(body["general"], json!("assistants"));
    fn count(nodes: &Value, with_bot: &mut usize, all: &mut usize) {
        for node in nodes.as_array().unwrap() {
            *all += 1;
            if node["has_bot"] == json!(true) && node["provider"] == json!("demo") {
                *with_bot += 1;
            }
            count(&node["children"], with_bot, all);
        }
    }
    let (mut with_bot, mut all) = (0, 0);
    count(&body["tree"], &mut with_bot, &mut all);
    assert_eq!((with_bot, all), (6, 6));
    // A folder that appears later gets its bot on the next read.
    let mut memory = rig.app.memory("alice").unwrap();
    space(&mut memory, "alice", "later", Some("root"));
    drop(memory);
    let again = as_person(&app, &rig.alice, "GET", "/api/bots/v1/tree", None).await.json();
    let store = rig.app.memory("alice").unwrap();
    assert!(store.bot("alice", "later").unwrap().is_some());
    assert_eq!(again["tree"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_general_law_reaches_every_root_and_a_child_can_except_it_with_a_reason() {
    let rig = rig();
    let app = router(&rig);
    let general = add(&app, &rig, "assistants", "law", "be brief").await;
    add(&app, &rig, "house", "law", "house law").await;
    add(&app, &rig, "harness", "law", "harness law").await;
    let garden = effective(&app, &rig, "garden").await;
    assert_eq!(texts(&garden, "laws"), ["be brief", "house law"]);
    assert_eq!(garden["effective"]["laws"][0]["owner"], json!("assistants"));
    assert_eq!(garden["general"], json!("assistants"));
    assert_eq!(texts(&effective(&app, &rig, "harness").await, "laws"), ["be brief", "harness law"]);
    // From the garden: no way to touch the item of another folder.
    let retire = as_person(&app, &rig.alice, "POST", &laws("garden", &format!("/items/{general}/retire")), Some(json!({}))).await;
    assert_eq!(retire.status, 404);
    let edit = as_person(&app, &rig.alice, "POST", &laws("garden", &format!("/items/{general}")), Some(json!({ "text": "weaker" }))).await;
    assert_eq!(edit.status, 404);
    // A child folder can declare that an inherited law, even a general one, does not apply
    // here, with a reason. The sibling root and the other folders still hold it.
    let short = as_person(
        &app, &rig.alice, "POST", &laws("garden", "/exceptions"),
        Some(json!({ "target_space": "assistants", "target_item": general, "reason": "" })),
    ).await;
    assert_eq!(short.status, 400, "a reason is required");
    let except = as_person(
        &app, &rig.alice, "POST", &laws("garden", "/exceptions"),
        Some(json!({ "target_space": "assistants", "target_item": general, "reason": "not here" })),
    ).await;
    assert_eq!(except.status, 201, "{}", except.body);
    let garden = effective(&app, &rig, "garden").await;
    assert_eq!(texts(&garden, "laws"), ["house law"]);
    assert_eq!(garden["effective"]["excepted"][0]["reason"], json!("not here"));
    assert_eq!(texts(&effective(&app, &rig, "harness").await, "laws"), ["be brief", "harness law"]);
    assert_eq!(texts(&effective(&app, &rig, "house").await, "laws"), ["be brief", "house law"]);
    // Only its folder edits it.
    let edit = as_person(&app, &rig.alice, "POST", &laws("assistants", &format!("/items/{general}")), Some(json!({ "text": "be very brief" }))).await;
    assert_eq!(edit.status, 200, "{}", edit.body);
    assert_eq!(texts(&effective(&app, &rig, "house").await, "laws")[0], "be very brief");
    assert_eq!(texts(&effective(&app, &rig, "garden").await, "laws"), ["house law"], "the exception stays");
}

#[tokio::test]
async fn truth_maps_to_law_exception_link_and_legacy_promotion() {
    let rig = rig();
    let app = router(&rig);
    // The transition keeps accepting `truth` and stores a law.
    let truth = add(&app, &rig, "house", "truth", "heated in winter").await;
    let house = effective(&app, &rig, "house").await;
    assert_eq!(texts(&house, "laws"), ["heated in winter"]);
    assert_eq!(house["effective"]["laws"][0]["kind"], json!("law"));
    assert!(house["effective"].get("truths").is_none(), "one list only");
    let except = as_person(
        &app, &rig.alice, "POST", &laws("garden", "/exceptions"),
        Some(json!({ "target_space": "house", "target_item": truth, "reason": "" })),
    ).await;
    assert_eq!(except.status, 400, "a reason is required");
    let except = as_person(
        &app, &rig.alice, "POST", &laws("garden", "/exceptions"),
        Some(json!({ "target_space": "house", "target_item": truth, "reason": "open air" })),
    ).await;
    assert_eq!(except.status, 201, "{}", except.body);
    let garden = effective(&app, &rig, "garden").await;
    assert!(texts(&garden, "laws").is_empty());
    assert_eq!(garden["effective"]["excepted"][0]["reason"], json!("open air"));
    assert_eq!(texts(&effective(&app, &rig, "house").await, "laws"), ["heated in winter"]);
    let audit = rig.app.memory("alice").unwrap().bot_audit_rows("alice", "garden", 10).unwrap();
    assert!(audit.iter().any(|row| row.0 == "law_excepted"), "journaled");

    // Link: edit in one place, read in the other.
    let law = add(&app, &rig, "projects", "law", "shared v1").await;
    let linked = as_person(&app, &rig.alice, "POST", &laws("harness", "/links"), Some(json!({ "target_space": "projects", "target_item": law }))).await;
    assert_eq!(linked.status, 201, "{}", linked.body);
    let view = effective(&app, &rig, "harness").await;
    assert_eq!(view["effective"]["laws"][0]["via"], json!("linked"));
    as_person(&app, &rig.alice, "POST", &laws("projects", &format!("/items/{law}")), Some(json!({ "text": "shared v2" }))).await;
    assert_eq!(texts(&effective(&app, &rig, "harness").await, "laws"), ["shared v2"]);
    let catalogue = as_person(&app, &rig.alice, "GET", &laws("garden", "/catalogue"), None).await.json();
    assert!(catalogue["items"].as_array().unwrap().iter().any(|i| i["id"] == json!(law)));

    // Legacy note: visible in the chain, promoted with its source, note untouched.
    let mut memory = rig.app.memory("alice").unwrap();
    let note = memory
        .append("alice", "root", EventKind::NoteCreated, "t", json!({ "title": "Old rules", "body": "Keep it short. Ask before buying.", "tags": ["instructions"], "pinned": true }))
        .unwrap()
        .id;
    drop(memory);
    let view = effective(&app, &rig, "garden").await;
    assert_eq!(view["effective"]["legacy"][0]["note_id"], json!(note));
    let bad = as_person(&app, &rig.alice, "POST", &laws("garden", "/promote"), Some(json!({ "note_id": note, "kind": "law", "passage": "invented" }))).await;
    assert_eq!(bad.status, 400);
    let ok = as_person(&app, &rig.alice, "POST", &laws("garden", "/promote"), Some(json!({ "note_id": note, "kind": "law", "passage": "Ask before buying." }))).await;
    assert_eq!(ok.status, 201, "{}", ok.body);
    let view = effective(&app, &rig, "garden").await;
    let source = view["effective"]["laws"][0]["source"].as_str().unwrap().to_string();
    assert_eq!(view["sources"][&source]["note_id"], json!(note));
    assert_eq!(view["effective"]["legacy"].as_array().unwrap().len(), 1, "the note is still there");

    // Import with a source note, idempotent.
    let body = json!({ "items": [{ "kind": "truth", "text": "from the triage", "source_note": note }] });
    let first = as_person(&app, &rig.alice, "POST", &laws("garden", "/import"), Some(body.clone())).await;
    assert_eq!(first.status, 201, "{}", first.body);
    assert_eq!(first.json()["created"][0]["kind"], json!("law"));
    let second = as_person(&app, &rig.alice, "POST", &laws("garden", "/import"), Some(body)).await;
    assert_eq!(second.json()["skipped"], json!(1));
}

#[tokio::test]
async fn the_perimeter_refuses_a_sibling_and_other_accounts_see_nothing() {
    let rig = rig();
    let app = router(&rig);
    add(&app, &rig, "projects", "law", "projects only").await;
    // As the bot of `garden`: its own folder and above are readable, a sibling branch is not.
    let own = as_person(&app, &rig.alice, "GET", &format!("{}?as=garden", laws("garden", "")), None).await;
    assert_eq!(own.status, 200);
    let sibling = as_person(&app, &rig.alice, "GET", &format!("{}?as=garden", laws("projects", "")), None).await;
    assert_eq!((sibling.status, sibling.code().as_str()), (403, "outside_perimeter"));
    let above = as_person(&app, &rig.alice, "GET", &format!("{}?as=garden", laws("house", "")), None).await;
    assert_eq!(above.status, 403, "a bot reads its subtree, not the folders above it");
    let audit = rig.app.memory("alice").unwrap().bot_audit_rows("alice", "garden", 10).unwrap();
    assert!(audit.iter().any(|row| row.0 == "laws_read_refused"));
    // Another account does not see the folder, and a write without CSRF is refused.
    assert_eq!(as_person(&app, &rig.bob, "GET", &laws("garden", ""), None).await.status, 404);
    let cookie = format!("arcula_session={}; arcula_csrf=csrf-value", rig.alice);
    let headers = [("cookie", cookie.as_str()), ("origin", "https://scribe.test"), ("content-type", "application/json")];
    let reply = call(&app, "POST", &laws("garden", "/items"), &headers, Some(json!({ "kind": "law", "text": "x" }))).await;
    assert_eq!(reply.status, 403);
    let unauthenticated = call(&app, "GET", &laws("garden", ""), &[], None).await;
    assert_eq!(unauthenticated.status, 401);
}

#[tokio::test]
async fn the_system_prompt_of_a_bot_is_the_effective_list() {
    let rig = rig();
    let app = router(&rig);
    add(&app, &rig, "assistants", "law", "general law").await;
    add(&app, &rig, "garden", "truth", "garden fact").await;
    let view = effective(&app, &rig, "garden").await;
    let text = view["text"].as_str().unwrap();
    assert!(text.contains("## Laws (must be followed)") && !text.contains("## Truths"), "{text}");
    let (general, garden) = (text.find("general law").unwrap(), text.find("garden fact").unwrap());
    assert!(general < garden, "general first, then the folder chain: {text}");
    assert!(text.contains("[General]") || text.contains("[assistants]"));
}
