// SPDX-License-Identifier: AGPL-3.0-only
//! Ticket routes of the bots API (#216): authentication and CSRF as for the other routes, the
//! perimeter of the chat on every operation, and the structured refusals. A throwaway
//! instance with invented data.
#![cfg(feature = "bots")]

use std::net::SocketAddr;

use arcula_core::tickets::{Actor, TicketState};
use arcula_core::{EventKind, Store};
use arcula_server::bots::Runtime;
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Method, Request};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

const HOST: &str = "scribe.test";
const TOKEN: &str = "test-token-0123456789-abcdefghij";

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
    for (name, parent) in [("root", None), ("house", Some("root")), ("garden", Some("house")), ("projects", Some("root"))] {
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

fn path(space: &str, rest: &str) -> String {
    format!("/api/bots/v1/spaces/{space}/tickets{rest}")
}

async fn create(app: &axum::Router, rig: &Rig, space_name: &str, title: &str) -> Value {
    let reply = as_person(app, &rig.alice, "POST", &path(space_name, ""), Some(json!({ "title": title }))).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    reply.json()["ticket"].clone()
}

#[tokio::test]
async fn a_ticket_goes_from_creation_to_done_through_the_routes() {
    let rig = rig();
    let app = router(&rig);
    let ticket = create(&app, &rig, "garden", "Prune the hedge").await;
    let id = ticket["id"].as_str().unwrap().to_string();
    assert_eq!((ticket["state"].clone(), ticket["version"].clone(), ticket["space"].clone()), (json!("open"), json!(1), json!("garden")));

    let claim = as_person(&app, &rig.alice, "POST", &path("garden", &format!("/{id}/claim")), Some(json!({ "expected_version": 1 }))).await;
    assert_eq!(claim.status, 200, "{}", claim.body);
    let claimed = claim.json()["ticket"].clone();
    assert_eq!((claimed["state"].clone(), claimed["claimed_by"].clone(), claimed["version"].clone()), (json!("in_progress"), json!("alice"), json!(2)));
    assert!(claimed["lease_expires"].as_i64().unwrap() > 0);

    let comment = as_person(&app, &rig.alice, "POST", &path("garden", &format!("/{id}/comments")), Some(json!({ "text": "Started" }))).await;
    assert_eq!(comment.status, 201);
    assert_eq!(comment.json()["ticket"]["comments"][0]["text"], "Started");

    let done = as_person(&app, &rig.alice, "POST", &path("garden", &format!("/{id}/transition")), Some(json!({ "state": "done", "expected_version": 2, "result": "Trimmed" }))).await;
    assert_eq!(done.status, 200, "{}", done.body);
    assert_eq!(done.json()["ticket"]["state"], "done");
    assert!(done.json()["ticket"]["claimed_by"].is_null());

    // Open tickets only, unless asked; the journal tells the whole story.
    let open = as_person(&app, &rig.alice, "GET", &path("garden", ""), None).await.json();
    assert!(open["tickets"].as_array().unwrap().is_empty());
    let all = as_person(&app, &rig.alice, "GET", &path("garden", "?include_done=1"), None).await.json();
    assert_eq!(all["tickets"].as_array().unwrap().len(), 1);
    let detail = as_person(&app, &rig.alice, "GET", &path("garden", &format!("/{id}")), None).await.json();
    let actions: Vec<&str> = detail["journal"].as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["created", "claimed", "ticket_moved", "commented", "ticket_moved"]);

    // The tree counts what is open, for the space and the spaces above it.
    let other = create(&app, &rig, "garden", "Water").await;
    let tree = as_person(&app, &rig.alice, "GET", "/api/bots/v1/tree", None).await.json();
    let root = &tree["tree"][0];
    assert_eq!((root["id"].clone(), root["tickets_open"].clone()), (json!("root"), json!(1)));
    assert_eq!(root["children"][0]["children"][0]["tickets_open"], 1);
    assert_eq!(other["state"], "open");
}

#[tokio::test]
async fn refusals_are_structured() {
    let rig = rig();
    let app = router(&rig);
    let ticket = create(&app, &rig, "garden", "Refusals").await;
    let id = ticket["id"].as_str().unwrap();
    let go = |rest: String, body: Value| {
        let (app, session) = (app.clone(), rig.alice.clone());
        async move { as_person(&app, &session, "POST", &path("garden", &rest), Some(body)).await }
    };
    // A change of state without a version, and with a stale one.
    let reply = go(format!("/{id}/transition"), json!({ "state": "in_progress" })).await;
    assert_eq!((reply.status, reply.code()), (400, "invalid".into()));
    assert_eq!(reply.json()["error"]["field"], "expected_version");
    let reply = go(format!("/{id}/transition"), json!({ "state": "needs_review", "expected_version": 9 })).await;
    assert_eq!((reply.status, reply.code()), (409, "stale_version".into()));
    assert_eq!(reply.json()["error"]["current_version"], 1);
    // Bad input.
    assert_eq!(go(format!("/{id}/transition"), json!({ "state": "blocked", "expected_version": 1 })).await.status, 400);
    assert_eq!(go(format!("/{id}/transition"), json!({ "state": "open", "expected_version": 1 })).await.code(), "invalid_transition");
    assert_eq!(go(format!("/{id}/comments"), json!({ "text": "  " })).await.code(), "invalid");
    assert_eq!(go(format!("/{id}/comments"), json!({ "text": "x".repeat(601) })).await.code(), "invalid");
    assert_eq!(go(String::new(), json!({ "title": "" })).await.code(), "invalid");
    assert_eq!(go(String::new(), json!({ "title": "a", "unknown": 1 })).await.code(), "invalid");
    assert_eq!(go(format!("/{id}/release"), json!({})).await.code(), "not_holder");
    // Waiting needs a ticket, and needs_you a question.
    let reply = go(format!("/{id}/transition"), json!({ "state": "waiting", "expected_version": 1 })).await;
    assert_eq!(reply.json()["error"]["field"], "waiting_on");
    let reply = go(format!("/{id}/transition"), json!({ "state": "needs_you", "expected_version": 1 })).await;
    assert_eq!(reply.json()["error"]["field"], "question");

    // Held by a bot: the person cannot claim, and can take it back.
    let store = rig.app.memory("alice").unwrap();
    let scope = vec!["garden".to_string()];
    store.ticket_claim("alice", &scope, id, &Actor::Bot("garden".into()), None, arcula_core::now()).unwrap();
    let reply = go(format!("/{id}/claim"), json!({})).await;
    assert_eq!((reply.status, reply.code()), (409, "held".into()));
    assert_eq!(reply.json()["error"]["holder"], "bot:garden");
    assert_eq!(go(format!("/{id}/release"), json!({})).await.status, 200);

    // The close guard: an open child, then an unanswered question.
    let child = go(String::new(), json!({ "title": "Child", "parent": id })).await.json()["ticket"].clone();
    let version = |reply: &Reply| reply.json()["ticket"]["version"].as_i64().unwrap();
    let current = as_person(&app, &rig.alice, "GET", &path("garden", &format!("/{id}")), None).await.json()["ticket"]["version"].as_i64().unwrap();
    let reply = go(format!("/{id}/transition"), json!({ "state": "done", "expected_version": current })).await;
    assert_eq!((reply.status, reply.code()), (409, "close_guard".into()));
    assert_eq!(reply.json()["error"]["blockers"][0]["kind"], "open_child");
    assert_eq!(reply.json()["error"]["blockers"][0]["id"], child["id"]);
    let asked = go(format!("/{id}/transition"), json!({ "state": "needs_you", "expected_version": current, "question": "Which one?" })).await;
    assert_eq!(asked.status, 200, "{}", asked.body);
    let reply = go(format!("/{id}/transition"), json!({ "state": "done", "expected_version": version(&asked) })).await;
    assert_eq!(reply.json()["error"]["blockers"].as_array().unwrap().iter().map(|b| b["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["open_child", "unanswered_question"]);
}

#[tokio::test]
async fn the_perimeter_of_the_chat_applies_to_every_route() {
    let rig = rig();
    let app = router(&rig);
    let house = create(&app, &rig, "house", "House job").await;
    let garden = create(&app, &rig, "garden", "Garden job").await;
    let projects = create(&app, &rig, "projects", "Projects job").await;
    let (house_id, garden_id, projects_id) = (house["id"].as_str().unwrap(), garden["id"].as_str().unwrap(), projects["id"].as_str().unwrap());

    // From the house, the house and the garden; from the garden, the garden only.
    let titles = |reply: Reply| -> Vec<String> {
        reply.json()["tickets"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap().to_string()).collect()
    };
    let mut seen = titles(as_person(&app, &rig.alice, "GET", &path("house", ""), None).await);
    seen.sort();
    assert_eq!(seen, ["Garden job", "House job"]);
    assert_eq!(titles(as_person(&app, &rig.alice, "GET", &path("garden", ""), None).await), ["Garden job"]);
    assert_eq!(titles(as_person(&app, &rig.alice, "GET", &path("root", ""), None).await).len(), 3);

    // A ticket outside, by any route, looks exactly like one that does not exist, and changes nothing.
    let missing = "0000000000000000000000000000dead";
    for outside in [house_id, projects_id, missing] {
        let calls = [
            ("GET", format!("/{outside}"), None),
            ("POST", format!("/{outside}/comments"), Some(json!({ "text": "hi" }))),
            ("POST", format!("/{outside}/claim"), Some(json!({}))),
            ("POST", format!("/{outside}/release"), Some(json!({}))),
            ("POST", format!("/{outside}/transition"), Some(json!({ "state": "done", "expected_version": 1 }))),
        ];
        for (method, rest, body) in calls {
            let reply = as_person(&app, &rig.alice, method, &path("garden", &rest), body).await;
            assert_eq!((reply.status, reply.code()), (404, "not_found".into()), "{method} {rest}");
        }
    }
    // A ticket cannot be created outside, nor under a parent outside.
    let reply = as_person(&app, &rig.alice, "POST", &path("garden", ""), Some(json!({ "title": "x", "space": "projects" }))).await;
    assert_eq!(reply.status, 404);
    let reply = as_person(&app, &rig.alice, "POST", &path("garden", ""), Some(json!({ "title": "x", "parent": house_id }))).await;
    assert_eq!(reply.status, 404);
    // Nothing moved.
    let store = rig.app.memory("alice").unwrap();
    let all: Vec<_> = ["house", "projects"]
        .into_iter()
        .flat_map(|s| store.tickets_in("alice", &[s.to_string()], None, true, 10, arcula_core::now()).unwrap())
        .collect();
    assert!(all.iter().all(|t| t.version == 1 && t.comments_count == 0 && t.holder.is_none() && t.state == TicketState::Open));
    // The refusals are journaled under the space that asked.
    let rows = store.bot_audit_rows("alice", "garden", 100).unwrap();
    assert!(rows.iter().filter(|(kind, _, _)| kind == "ticket_denied").count() >= 5, "{rows:?}");
    // The ticket of the garden is reachable from the house, which is above it.
    assert_eq!(as_person(&app, &rig.alice, "GET", &path("house", &format!("/{garden_id}")), None).await.status, 200);

    // A space that is not the account's is unknown, whatever the ticket.
    for session in [&rig.alice, &rig.bob] {
        let reply = as_person(&app, session, "GET", &path("secret", ""), None).await;
        assert_eq!(reply.status, if session == &rig.bob { 200 } else { 404 });
    }
    let reply = as_person(&app, &rig.bob, "GET", &path("garden", &format!("/{garden_id}")), None).await;
    assert_eq!(reply.status, 404);
    let reply = as_person(&app, &rig.alice, "GET", &path("nowhere", ""), None).await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn authentication_and_csrf_are_those_of_the_other_routes() {
    let rig = rig();
    let app = router(&rig);
    let ticket = create(&app, &rig, "garden", "Guarded").await;
    let id = ticket["id"].as_str().unwrap();
    let cookie = format!("arcula_session={}; arcula_csrf=csrf-value", rig.alice);
    // No credential: 401 before anything else.
    let reply = call(&app, "GET", &path("garden", ""), &[], None).await;
    assert_eq!((reply.status, reply.code()), (401, "unauthenticated".into()));
    let reply = call(&app, "POST", &path("garden", ""), &[("origin", "https://scribe.test")], Some(json!({ "title": "x" }))).await;
    assert_eq!(reply.status, 401);
    // Unsafe methods need the token, and a same-origin page.
    for rest in ["", &format!("/{id}/comments"), &format!("/{id}/claim"), &format!("/{id}/release"), &format!("/{id}/transition")] {
        let no_token = [("cookie", cookie.as_str()), ("origin", "https://scribe.test")];
        let reply = call(&app, "POST", &path("garden", rest), &no_token, Some(json!({ "title": "x", "text": "x" }))).await;
        assert_eq!((reply.status, reply.code()), (403, "csrf".into()), "{rest}");
        let foreign = [("cookie", cookie.as_str()), ("origin", "https://evil.test"), ("x-csrf-token", "csrf-value")];
        let reply = call(&app, "POST", &path("garden", rest), &foreign, Some(json!({ "title": "x", "text": "x" }))).await;
        assert_eq!((reply.status, reply.code()), (403, "forbidden_origin".into()), "{rest}");
    }
    // Nothing was written by the refused calls.
    let store = rig.app.memory("alice").unwrap();
    assert_eq!(store.tickets_in("alice", &["garden".to_string()], None, true, 10, arcula_core::now()).unwrap().len(), 1);
    // A body that is too large, or not JSON, is a clean 4xx.
    let reply = as_person(&app, &rig.alice, "POST", &path("garden", ""), Some(json!({ "title": "x".repeat(20_000) }))).await;
    assert_eq!(reply.status, 413);
}

#[tokio::test]
async fn local_mode_serves_the_same_routes_with_the_token() {
    let rig = rig();
    let app = arcula_server::router_with_bots(rig.app.clone(), Runtime::local(TOKEN, Some("alice")).unwrap())
        .layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))));
    let bearer = format!("Bearer {TOKEN}");
    let headers = [("host", "127.0.0.1:8791"), ("authorization", bearer.as_str()), ("content-type", "application/json")];
    let made = call(&app, "POST", &path("garden", ""), &headers, Some(json!({ "title": "Local" }))).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let listed = call(&app, "GET", &path("garden", ""), &headers, None).await.json();
    assert_eq!(listed["tickets"][0]["title"], "Local");
    let anonymous = call(&app, "GET", &path("garden", ""), &[("host", "127.0.0.1:8791")], None).await;
    assert_eq!(anonymous.status, 401);
}

#[tokio::test]
async fn a_ticket_carries_an_optional_period_and_the_patch_only_changes_what_it_names() {
    let rig = rig();
    let app = router(&rig);
    let made = as_person(&app, &rig.alice, "POST", &path("garden", ""), Some(json!({
        "title": "Prepare the beds", "start_date": "2027-01-04", "due_date": "2027-01-24"
    })))
    .await;
    assert_eq!(made.status, 201, "{}", made.body);
    let ticket = made.json()["ticket"].clone();
    let id = ticket["id"].as_str().unwrap().to_string();
    assert_eq!((ticket["start_date"].clone(), ticket["due_date"].clone()), (json!("2027-01-04"), json!("2027-01-24")));
    let version = ticket["version"].as_i64().unwrap();

    // The patch changes the dates it names and leaves the title alone.
    let patched = as_person(&app, &rig.alice, "PATCH", &path("garden", &format!("/{id}")), Some(json!({
        "start_date": "2027-01-06", "due_date": "2027-01-20", "expected_version": version
    })))
    .await;
    assert_eq!(patched.status, 200, "{}", patched.body);
    let ticket = patched.json()["ticket"].clone();
    assert_eq!(
        (ticket["title"].clone(), ticket["start_date"].clone(), ticket["due_date"].clone(), ticket["version"].as_i64().unwrap()),
        (json!("Prepare the beds"), json!("2027-01-06"), json!("2027-01-20"), version + 1)
    );
    // A due-only ticket (a milestone) accepts a start date later, and both can be cleared.
    let due_only = create(&app, &rig, "garden", "Order seeds").await;
    let due_id = due_only["id"].as_str().unwrap();
    let dated = as_person(&app, &rig.alice, "PATCH", &path("garden", &format!("/{due_id}")), Some(json!({
        "due_date": "2027-01-07", "expected_version": 1
    })))
    .await;
    assert_eq!(dated.status, 200, "{}", dated.body);
    assert_eq!(dated.json()["ticket"]["start_date"], Value::Null);
    let cleared = as_person(&app, &rig.alice, "PATCH", &path("garden", &format!("/{due_id}")), Some(json!({
        "due_date": null, "expected_version": 2
    })))
    .await;
    assert_eq!(cleared.status, 200, "{}", cleared.body);
    assert_eq!(cleared.json()["ticket"]["due_date"], Value::Null);

    // Dates survive a move of state and are in the list.
    let moved = as_person(&app, &rig.alice, "POST", &path("garden", &format!("/{id}/transition")), Some(json!({
        "state": "in_progress", "expected_version": 2
    })))
    .await;
    assert_eq!(moved.status, 200, "{}", moved.body);
    assert_eq!((moved.json()["ticket"]["start_date"].clone(), moved.json()["ticket"]["due_date"].clone()), (json!("2027-01-06"), json!("2027-01-20")));
    let listed = as_person(&app, &rig.alice, "GET", &path("garden", ""), None).await.json();
    let row = listed["tickets"].as_array().unwrap().iter().find(|t| t["id"] == id.as_str()).unwrap();
    assert_eq!((row["start_date"].clone(), row["due_date"].clone()), (json!("2027-01-06"), json!("2027-01-20")));

    // Bad dates, an inverted period, a stale version and unknown fields are refused cleanly.
    let bad = as_person(&app, &rig.alice, "PATCH", &path("garden", &format!("/{id}")), Some(json!({
        "start_date": "2027-02-30"
    })))
    .await;
    assert_eq!((bad.status, bad.code()), (400, "invalid".into()));
    assert_eq!(bad.json()["error"]["field"], "start_date");
    let inverted = as_person(&app, &rig.alice, "PATCH", &path("garden", &format!("/{id}")), Some(json!({
        "due_date": "2027-01-01"
    })))
    .await;
    assert_eq!((inverted.status, inverted.code()), (400, "invalid".into()));
    assert_eq!(inverted.json()["error"]["field"], "due_date");
    let stale = as_person(&app, &rig.alice, "PATCH", &path("garden", &format!("/{id}")), Some(json!({
        "due_date": "2027-01-25", "expected_version": 1
    })))
    .await;
    assert_eq!((stale.status, stale.code()), (409, "stale_version".into()));
    let wrong = as_person(&app, &rig.alice, "PATCH", &path("garden", &format!("/{id}")), Some(json!({
        "start_date": 4
    })))
    .await;
    assert_eq!((wrong.status, wrong.code()), (400, "invalid".into()));
    assert_eq!(wrong.json()["error"]["field"], "start_date");
    let unknown = as_person(&app, &rig.alice, "PATCH", &path("garden", &format!("/{id}")), Some(json!({
        "dates": "tomorrow"
    })))
    .await;
    assert_eq!(unknown.status, 400);
    // Creation refuses an inverted period as well.
    let bad_create = as_person(&app, &rig.alice, "POST", &path("garden", ""), Some(json!({
        "title": "Bad period", "start_date": "2027-01-24", "due_date": "2027-01-04"
    })))
    .await;
    assert_eq!((bad_create.status, bad_create.code()), (400, "invalid".into()));
    // Nothing was written by the refused calls.
    let detail = as_person(&app, &rig.alice, "GET", &path("garden", &format!("/{id}")), None).await.json();
    assert_eq!((detail["ticket"]["start_date"].clone(), detail["ticket"]["due_date"].clone()), (json!("2027-01-06"), json!("2027-01-20")));
}
