// SPDX-License-Identifier: AGPL-3.0-only
// Folder creation of the bots API (#348): the folder, its bot, its mode, its roles and the job
// description and workflow stored as laws. A throwaway instance with invented data.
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
    fn field(&self) -> String {
        self.json()["error"]["field"].as_str().unwrap_or("").to_string()
    }
}

fn space(store: &mut Store, account: &str, name: &str, label: &str, parent: Option<&str>) {
    store.append(account, name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    store
        .append(account, name, EventKind::SpaceLabeled, "test", json!({ "label": label, "parent": parent }))
        .unwrap();
}

/// alice: assistants > roles > developer, root > house, root > garden. bob: secret.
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
    space(&mut memory, "alice", "assistants", "Assistants", None);
    space(&mut memory, "alice", "roles", "Roles", Some("assistants"));
    space(&mut memory, "alice", "developer", "Developer", Some("roles"));
    space(&mut memory, "alice", "root", "Workspace", None);
    space(&mut memory, "alice", "house", "House", Some("root"));
    space(&mut memory, "alice", "garden", "Garden", Some("root"));
    drop(memory);
    let mut memory = app.memory("bob").unwrap();
    space(&mut memory, "bob", "secret", "Secret", None);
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

async fn as_person(app: &axum::Router, session: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
    let cookie = format!("arcula_session={session}; arcula_csrf=csrf-value");
    let headers = [("cookie", cookie.as_str()), ("origin", "https://scribe.test"), ("x-csrf-token", "csrf-value"), ("content-type", "application/json")];
    call(app, method, path, &headers, body).await
}

async fn create(app: &axum::Router, session: &str, body: Value) -> Reply {
    as_person(app, session, "POST", "/api/bots/v1/spaces", Some(body)).await
}

fn find_node<'a>(nodes: &'a Value, id: &str) -> Option<&'a Value> {
    for node in nodes.as_array()? {
        if node["id"] == json!(id) {
            return Some(node);
        }
        if let Some(found) = find_node(&node["children"], id) {
            return Some(found);
        }
    }
    None
}

#[tokio::test]
async fn a_new_folder_appears_with_its_bot_mode_roles_and_laws() {
    let rig = rig();
    let app = router(&rig);
    // A law on the role proves that the selected role is worn by the new folder.
    let role_law = as_person(&app, &rig.alice, "POST", "/api/bots/v1/spaces/developer/laws/items", Some(json!({ "kind": "law", "text": "Test every change." }))).await;
    assert_eq!(role_law.status, 201, "{}", role_law.body);
    let job = "Grow vegetables in the garden.";
    let workflow = "1. Sow the seeds.\n2. Water every morning.\nSkills: keep a garden.";
    let made = create(
        &app,
        &rig.alice,
        json!({
            "name": "vegetables",
            "label": "Vegetables",
            "parent": "house",
            "mode": "plan",
            "roles": ["developer"],
            "laws": [
                { "kind": "law", "title": "Job description", "text": job },
                { "kind": "law", "title": "Workflow", "text": workflow }
            ]
        }),
    )
    .await;
    assert_eq!(made.status, 201, "{}", made.body);
    let body = made.json();
    assert_eq!(body["space"]["id"], json!("vegetables"));
    assert_eq!(body["space"]["label"], json!("Vegetables"));
    assert_eq!(body["space"]["parent"], json!("house"));
    assert_eq!(body["space"]["mode"], json!("plan"));
    assert_eq!(body["space"]["roles"], json!(["developer"]));
    assert_eq!(body["items"].as_array().unwrap().len(), 2);

    // The tree lists the new folder under its parent with its bot.
    let tree = as_person(&app, &rig.alice, "GET", "/api/bots/v1/tree", None).await;
    assert_eq!(tree.status, 200);
    let tree_body = tree.json();
    let node = find_node(&tree_body["tree"], "vegetables").expect("new folder in the tree");
    assert_eq!(node["label"], json!("Vegetables"));
    assert_eq!(node["has_bot"], json!(true));
    let house = find_node(&tree_body["tree"], "house").unwrap();
    assert!(house["children"].as_array().unwrap().iter().any(|child| child["id"] == json!("vegetables")));

    // The prompt gets the mode, the role and the two texts stored as laws of the folder.
    let laws = as_person(&app, &rig.alice, "GET", "/api/bots/v1/spaces/vegetables/laws", None).await;
    assert_eq!(laws.status, 200, "{}", laws.body);
    let view = laws.json();
    assert_eq!(view["label"], json!("Vegetables"));
    assert_eq!(view["parent"], json!("house"));
    assert_eq!(view["prompt"]["mode"], json!("plan"));
    assert_eq!(view["prompt"]["roles"][0]["name"], json!("developer"));
    let texts: Vec<&str> = view["effective"]["laws"].as_array().unwrap().iter().map(|item| item["text"].as_str().unwrap()).collect();
    assert!(texts.contains(&job), "{texts:?}");
    assert!(texts.contains(&workflow), "{texts:?}");
    assert!(texts.contains(&"Test every change."), "{texts:?}");
    let prompt = view["text"].as_str().unwrap();
    assert!(prompt.contains(job) && prompt.contains(workflow) && prompt.contains("Test every change."), "{prompt}");

    // The mode and roles are the explicit settings of the new folder, read by the config routes.
    let modes = as_person(&app, &rig.alice, "GET", "/api/bots/v1/autonomy/modes", None).await;
    assert_eq!(modes.status, 200, "{}", modes.body);
    let row = modes.json()["modes"].as_array().unwrap().iter().find(|m| m["space"] == json!("vegetables")).cloned().unwrap();
    assert_eq!(row["mode"], json!("plan"));
    assert_eq!(row["explicit"], json!("plan"));
    let worn = as_person(&app, &rig.alice, "GET", "/api/bots/v1/spaces/vegetables/roles", None).await;
    assert_eq!(worn.status, 200, "{}", worn.body);
    assert_eq!(worn.json()["own"], json!(["developer"]));
}

#[tokio::test]
async fn a_new_folder_without_mode_follows_the_tree_default() {
    let rig = rig();
    let app = router(&rig);
    let leaf = create(&app, &rig.alice, json!({ "name": "leaf", "label": "Leaf", "parent": "house" })).await;
    assert_eq!(leaf.status, 201, "{}", leaf.body);
    assert_eq!(leaf.json()["space"]["mode"], Value::Null);
    let leaf_laws = as_person(&app, &rig.alice, "GET", "/api/bots/v1/spaces/leaf/laws", None).await.json();
    assert_eq!(leaf_laws["prompt"]["mode"], json!("hybrid"));
    let root = create(&app, &rig.alice, json!({ "name": "newroot", "label": "New root" })).await;
    assert_eq!(root.status, 201, "{}", root.body);
    let root_laws = as_person(&app, &rig.alice, "GET", "/api/bots/v1/spaces/newroot/laws", None).await.json();
    assert_eq!(root_laws["prompt"]["mode"], json!("plan"));
    assert_eq!(root_laws["parent"], Value::Null);
}

#[tokio::test]
async fn a_new_folder_is_refused_for_duplicates_unknown_parents_and_bad_input() {
    let rig = rig();
    let app = router(&rig);
    let before = as_person(&app, &rig.alice, "GET", "/api/bots/v1/tree", None).await.json();
    let count = |tree: &Value| {
        fn walk(nodes: &Value) -> usize {
            nodes.as_array().unwrap().iter().map(|node| 1 + walk(&node["children"])).sum()
        }
        walk(&tree["tree"])
    };
    let before_count = count(&before);

    let duplicate = create(&app, &rig.alice, json!({ "name": "house", "label": "Other house" })).await;
    assert_eq!((duplicate.status, duplicate.code().as_str()), (409, "refused"));
    let unknown_parent = create(&app, &rig.alice, json!({ "name": "attic", "label": "Attic", "parent": "nowhere" })).await;
    assert_eq!((unknown_parent.status, unknown_parent.code().as_str()), (404, "not_found"));
    let self_parent = create(&app, &rig.alice, json!({ "name": "attic", "label": "Attic", "parent": "attic" })).await;
    assert_eq!((self_parent.status, self_parent.field().as_str()), (400, "parent"));
    for bad in ["Upper", "with space", "-dash", "dash-", "under_score", ""] {
        let reply = create(&app, &rig.alice, json!({ "name": bad, "label": "Bad" })).await;
        assert_eq!((reply.status, reply.field().as_str()), (400, "name"), "{bad}");
    }
    let bad_mode = create(&app, &rig.alice, json!({ "name": "attic", "label": "Attic", "mode": "boss" })).await;
    assert_eq!((bad_mode.status, bad_mode.field().as_str()), (400, "mode"));
    let bad_role = create(&app, &rig.alice, json!({ "name": "attic", "label": "Attic", "roles": ["ghost"] })).await;
    assert_eq!((bad_role.status, bad_role.field().as_str()), (400, "roles"));
    let long_law = create(&app, &rig.alice, json!({ "name": "attic", "label": "Attic", "laws": [{ "kind": "law", "text": "x".repeat(1201) }] })).await;
    assert_eq!((long_law.status, long_law.field().as_str()), (400, "laws"));
    let empty_law = create(&app, &rig.alice, json!({ "name": "attic", "label": "Attic", "laws": [{ "kind": "law", "text": "  " }] })).await;
    assert_eq!((empty_law.status, empty_law.field().as_str()), (400, "laws"));
    let bad_json = call(&app, "POST", "/api/bots/v1/spaces", &[("cookie", &format!("arcula_session={}; arcula_csrf=csrf-value", rig.alice)), ("origin", "https://scribe.test"), ("x-csrf-token", "csrf-value")], None).await;
    assert_eq!(bad_json.status, 400);
    assert_eq!(bad_json.code(), "invalid");

    // Nothing was created by any refused call, and the first valid call reserves the name.
    let after = as_person(&app, &rig.alice, "GET", "/api/bots/v1/tree", None).await.json();
    assert_eq!(count(&after), before_count);
    let made = create(&app, &rig.alice, json!({ "name": "attic", "label": "Attic", "parent": "house" })).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let again = create(&app, &rig.alice, json!({ "name": "attic", "label": "Attic again" })).await;
    assert_eq!((again.status, again.code().as_str()), (409, "refused"));
    assert_eq!(count(&as_person(&app, &rig.alice, "GET", "/api/bots/v1/tree", None).await.json()), before_count + 1);
}

#[tokio::test]
async fn creating_a_folder_needs_a_session_and_stays_in_the_own_account() {
    let rig = rig();
    let app = router(&rig);
    let anonymous = call(&app, "POST", "/api/bots/v1/spaces", &[("host", HOST), ("origin", "https://scribe.test"), ("content-type", "application/json")], Some(json!({ "name": "attic", "label": "Attic" }))).await;
    assert_eq!(anonymous.status, 401);
    assert_eq!(anonymous.code(), "unauthenticated");

    // Bob cannot attach his folder to one of Alice's folders.
    let stolen_parent = create(&app, &rig.bob, json!({ "name": "attic", "label": "Attic", "parent": "house" })).await;
    assert_eq!((stolen_parent.status, stolen_parent.code().as_str()), (404, "not_found"));
    let bob_made = create(&app, &rig.bob, json!({ "name": "attic", "label": "Bob attic" })).await;
    assert_eq!(bob_made.status, 201, "{}", bob_made.body);
    let alice_tree = as_person(&app, &rig.alice, "GET", "/api/bots/v1/tree", None).await.json();
    assert!(find_node(&alice_tree["tree"], "attic").is_none());
    let bob_tree = as_person(&app, &rig.bob, "GET", "/api/bots/v1/tree", None).await.json();
    assert!(find_node(&bob_tree["tree"], "attic").is_some());
    // The name is free in Alice's account even though Bob just took it in his own.
    let alice_made = create(&app, &rig.alice, json!({ "name": "attic", "label": "Alice attic" })).await;
    assert_eq!(alice_made.status, 201, "{}", alice_made.body);
}
