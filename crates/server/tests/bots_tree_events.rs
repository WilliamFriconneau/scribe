// SPDX-License-Identifier: AGPL-3.0-only
//! Live folder-tree channel (#336): one event per folder write, whatever the entry point,
//! with no folder data in the frame, scoped to the account and reusable after a reconnect.
#![cfg(feature = "bots")]

use std::net::SocketAddr;
use std::time::Duration;

use arcula_core::bots::write::RunEnd;
use arcula_core::tickets::{Actor, Extras, TicketState};
use arcula_core::{EventKind, KeyAuth, Store};
use arcula_server::bots::Runtime;
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Method, Request};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tower::ServiceExt;

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

const WAIT: Duration = Duration::from_secs(10);

struct Rig {
    _dir: tempfile::TempDir,
    app: arcula_server::App,
    router: axum::Router,
    alice: String,
    bob: String,
    port: u16,
}

fn space(store: &mut Store, account: &str, name: &str, label: &str, parent: Option<&str>) {
    store.append(account, name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    store
        .append(account, name, EventKind::SpaceLabeled, "test", json!({ "label": label, "parent": parent }))
        .unwrap();
}

/// alice: root > house, root > projects. bob: secret.
async fn rig() -> Rig {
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
    space(&mut memory, "alice", "root", "Workspace", None);
    space(&mut memory, "alice", "house", "House", Some("root"));
    space(&mut memory, "alice", "projects", "Projects", Some("root"));
    drop(memory);
    let mut memory = app.memory("bob").unwrap();
    space(&mut memory, "bob", "secret", "Secret", None);
    drop(memory);
    let router = arcula_server::router_with_bots(app.clone(), Runtime::session());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let serving = router.clone().layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))));
    tokio::spawn(async move {
        axum::serve(listener, serving.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
    });
    Rig { _dir: dir, app, router, alice, bob, port }
}

async fn connect(rig: &Rig, session: &str, after: Option<u64>) -> Result<Socket, WsError> {
    let query = after.map(|seq| format!("?after={seq}")).unwrap_or_default();
    let mut request = format!("ws://127.0.0.1:{}/api/bots/v1/tree/events{query}", rig.port)
        .into_client_request()
        .unwrap();
    let headers = request.headers_mut();
    headers.insert("cookie", format!("arcula_session={session}; arcula_csrf=csrf-value").parse().unwrap());
    headers.insert("origin", format!("http://127.0.0.1:{}", rig.port).parse().unwrap());
    headers.insert("sec-websocket-protocol", "scribe.v1".parse().unwrap());
    tokio_tungstenite::connect_async(request).await.map(|(socket, _)| socket)
}

async fn next(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(WAIT, socket.next()).await.expect("a frame in time").expect("open").unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(text.as_str()).unwrap();
        }
    }
}

async fn web_create(rig: &Rig, session: &str, body: Value) -> (u16, Value) {
    let cookie = format!("arcula_session={session}; arcula_csrf=csrf-value");
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/bots/v1/spaces")
        .header("host", "scribe.test")
        .header("cookie", cookie)
        .header("origin", "https://scribe.test")
        .header("x-csrf-token", "csrf-value")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = rig.router.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn web_get(rig: &Rig, session: &str, path: &str) -> (u16, Value) {
    web_get_on(&rig.router, session, path).await
}

async fn web_get_on(router: &axum::Router, session: &str, path: &str) -> (u16, Value) {
    let cookie = format!("arcula_session={session}; arcula_csrf=csrf-value");
    let request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("host", "scribe.test")
        .header("cookie", cookie)
        .header("origin", "https://scribe.test")
        .header("x-csrf-token", "csrf-value")
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn find_node<'a>(tree: &'a Value, id: &str) -> &'a Value {
    fn walk<'a>(nodes: &'a [Value], id: &str) -> Option<&'a Value> {
        for node in nodes {
            if node["id"] == id { return Some(node); }
            if let Some(found) = walk(node["children"].as_array().map(Vec::as_slice).unwrap_or(&[]), id) {
                return Some(found);
            }
        }
        None
    }
    walk(tree["tree"].as_array().map(Vec::as_slice).unwrap_or(&[]), id).unwrap_or_else(|| panic!("node {id} in {tree}"))
}

fn mcp(rig: &Rig, name: &str, arguments: Value) -> Value {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments }
    });
    let reply = arcula_server::mcp::dispatch(&rig.app, &KeyAuth::local("alice"), &request)
        .unwrap_or_else(|| panic!("{name} answered"));
    assert_ne!(reply["result"]["isError"], json!(true), "{name}: {reply}");
    reply
}

#[tokio::test]
async fn folder_writes_emit_one_data_free_frame_per_account_and_resume_after_reconnect() {
    let rig = rig().await;
    let mut alice = connect(&rig, &rig.alice, None).await.expect("alice opens");
    let mut bob = connect(&rig, &rig.bob, None).await.expect("bob opens");

    // Web creation, MCP move, MCP retire: one frame each, only the change kind and its number.
    let (status, body) = web_create(&rig, &rig.alice, json!({ "name": "rough", "label": "Rough notes", "parent": "house" })).await;
    assert_eq!(status, 201, "{body}");
    let first = next(&mut alice).await;
    let base = first["seq"].as_u64().expect("a numbered frame");
    assert_eq!(first, json!({ "type": "folders", "change": "space_created", "seq": base }));

    mcp(&rig, "space_move", json!({ "name": "rough", "parent": "root" }));
    let second = next(&mut alice).await;
    assert_eq!(second, json!({ "type": "folders", "change": "space_labeled", "seq": base + 1 }));

    mcp(&rig, "space_retire", json!({ "space": "rough" }));
    let third = next(&mut alice).await;
    assert_eq!(third, json!({ "type": "folders", "change": "space_retired", "seq": base + 2 }));

    // No folder name, label or content travels in a frame; bob's stream never sees alice's writes.
    for frame in [&first, &second, &third] {
        let keys: Vec<&String> = frame.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 3, "{frame}");
        assert!(frame.get("seq").is_some() && frame.get("change").is_some() && frame.get("type").is_some());
    }
    assert!(tokio::time::timeout(Duration::from_millis(250), bob.next()).await.is_err());

    // The retired folder's page can name it and offer its former parent, only to its own account.
    let (status, former) = web_get(&rig, &rig.alice, "/api/bots/v1/spaces/rough/former").await;
    assert_eq!(status, 200, "{former}");
    assert_eq!(former, json!({ "retired": true, "label": "Rough notes", "parent": { "id": "root", "label": "Workspace" } }));
    let (status, _) = web_get(&rig, &rig.bob, "/api/bots/v1/spaces/rough/former").await;
    assert_eq!(status, 404);

    // A reconnecting client gets what it missed; a fresh one only gets new writes.
    let mut resumed = connect(&rig, &rig.alice, Some(base)).await.expect("resume opens");
    assert_eq!(next(&mut resumed).await, second);
    assert_eq!(next(&mut resumed).await, third);
    let mut fresh = connect(&rig, &rig.alice, None).await.expect("fresh opens");
    mcp(&rig, "space_create", json!({ "name": "attic", "label": "Attic", "parent": "house" }));
    let fourth = next(&mut alice).await;
    assert_eq!(fourth["change"], json!("space_labeled"));
    assert_eq!(fourth["seq"], json!(base + 3));
    assert_eq!(next(&mut fresh).await, fourth);
    assert_eq!(next(&mut resumed).await, fourth);

    // A client ahead of the server (server restarted) resyncs and still receives the next write.
    let mut behind = connect(&rig, &rig.alice, Some(base + 100)).await.expect("resync opens");
    let resync = next(&mut behind).await;
    assert_eq!(resync["type"], json!("resync"));
    assert_eq!(resync["seq"], json!(base + 3));
    mcp(&rig, "space_create", json!({ "name": "cellar", "label": "Cellar", "parent": "house" }));
    let fifth = next(&mut alice).await;
    assert_eq!(fifth, json!({ "type": "folders", "change": "space_labeled", "seq": base + 4 }));
    assert_eq!(next(&mut behind).await, fifth);
    assert!(tokio::time::timeout(Duration::from_millis(250), bob.next()).await.is_err());
    alice.close(None).await.ok();
}
#[tokio::test]
async fn bot_state_tells_working_waiting_error_and_collapsed_child_activity() {
    let rig = rig().await;
    // The first tree read bootstraps the bots of every live folder.
    let (status, first) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    assert_eq!(status, 200, "{first}");
    let house = find_node(&first, "house");
    assert_eq!(house["has_bot"], json!(true));
    assert_eq!(house["state"], json!("idle"));
    assert_eq!(house["state_since"], Value::Null);
    assert_eq!(house["last_activity_at"], Value::Null);
    assert_eq!(house["child_active"], json!(false));
    assert_eq!(house["child_state"], Value::Null);
    let mut alice = connect(&rig, &rig.alice, None).await.expect("alice opens");

    // Working: since, task title, and an ancestor says a child is active.
    let now = arcula_core::now();
    let memory = rig.app.memory("alice").unwrap();
    memory.bot_add_message("alice", "house", None, "user", "Plan the spring sowing", "[]", now).unwrap();
    let run = memory.bot_run_start("alice", "house", None, "demo", Some("demo-small"), now).unwrap();
    drop(memory);
    let frame = next(&mut alice).await;
    assert_eq!(frame["type"], json!("bots"));
    assert_eq!(frame["change"], json!("state"));
    let (status, tree) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    assert_eq!(status, 200, "{tree}");
    let house = find_node(&tree, "house");
    assert_eq!(house["state"], json!("working"), "{house}");
    assert_eq!(house["state_since"], json!(now));
    assert_eq!(house["task_title"], json!("Plan the spring sowing"));
    assert_eq!(find_node(&tree, "root")["child_active"], json!(true));
    assert_eq!(find_node(&tree, "root")["child_state"], json!("working"));
    assert_eq!(house["child_active"], json!(false));
    assert_eq!(house["child_state"], Value::Null);

    // Waiting for the owner: an approval widget stays pending after the run ends.
    let expires = now + 3600;
    let events = json!([{
        "type": "widget", "id": "w-approval", "kind": "approval", "expires": expires,
        "props": { "tool": "read_notes", "summary": "Read notes in the current scope (read only)." }
    }]).to_string();
    let memory = rig.app.memory("alice").unwrap();
    memory.bot_add_message("alice", "house", Some(run), "assistant", "", &events, now + 1).unwrap();
    memory.bot_run_finish("alice", run, RunEnd::Succeeded, 2, 3, None, now + 2).unwrap();
    drop(memory);
    let _ = next(&mut alice).await;
    let (status, tree) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    assert_eq!(status, 200, "{tree}");
    let house = find_node(&tree, "house");
    assert_eq!(house["state"], json!("waiting"), "{house}");
    assert_eq!(house["waiting_for"], json!("person"));
    assert_eq!(house["waiting_detail"], json!("Read notes in the current scope (read only)."));
    assert_eq!(house["task_title"], Value::Null);
    assert_eq!(find_node(&tree, "root")["child_state"], json!("waiting"));

    // Waiting wins over working below: another folder working does not hide the waiting child.
    let memory = rig.app.memory("alice").unwrap();
    let other_run = memory.bot_run_start("alice", "projects", None, "demo", None, now + 2).unwrap();
    drop(memory);
    let _ = next(&mut alice).await;
    let (_, tree) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    assert_eq!(find_node(&tree, "projects")["state"], json!("working"));
    assert_eq!(find_node(&tree, "root")["child_state"], json!("waiting"));
    let memory = rig.app.memory("alice").unwrap();
    memory.bot_run_finish("alice", other_run, RunEnd::Succeeded, 1, 1, None, now + 2).unwrap();
    drop(memory);
    let _ = next(&mut alice).await;

    // Settling the approval brings the bot back to idle with its last activity time.
    let memory = rig.app.memory("alice").unwrap();
    assert!(memory.bot_widget_settle("alice", "house", "w-approval", &json!({ "action": "allow", "kind": "approval" }), now + 3).unwrap());
    drop(memory);
    let _ = next(&mut alice).await;
    let (_, tree) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    let house = find_node(&tree, "house");
    assert_eq!(house["state"], json!("idle"), "{house}");
    assert_eq!(house["last_activity_at"], json!(now + 3));
    assert_eq!(find_node(&tree, "root")["child_state"], Value::Null);

    // Failure: the bot stopped on an error, with the time it stopped.
    let memory = rig.app.memory("alice").unwrap();
    memory.bot_add_message("alice", "house", None, "user", "Run the failing script", "[]", now + 4).unwrap();
    let failed = memory.bot_run_start("alice", "house", None, "demo", None, now + 4).unwrap();
    memory.bot_run_finish("alice", failed, RunEnd::Failed, 1, 1, Some("provider"), now + 5).unwrap();
    drop(memory);
    let _ = next(&mut alice).await;
    let _ = next(&mut alice).await;
    let (_, tree) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    let house = find_node(&tree, "house");
    assert_eq!(house["state"], json!("error"), "{house}");
    assert_eq!(house["state_since"], json!(now + 5));
    assert_eq!(house["task_title"], Value::Null);
    assert_eq!(find_node(&tree, "root")["child_active"], json!(true));
    assert_eq!(find_node(&tree, "root")["child_state"], json!("error"));

    // Waiting tickets: a question for the owner, then a build another ticket waits on.
    let scope = vec!["root".to_string(), "house".to_string(), "projects".to_string()];
    let person = Actor::Person("alice".into());
    let memory = rig.app.memory("alice").unwrap();
    let question = memory.ticket_create("alice", &scope, "projects", "Pick the garden colours", "", None, &person, now + 6).unwrap();
    memory.ticket_transition("alice", &scope, &question.id, TicketState::NeedsYou, question.version, &person, &Extras { question: Some("Which colour should I use?"), ..Default::default() }, now + 7).unwrap();
    drop(memory);
    let _ = next(&mut alice).await;
    let (_, tree) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    let projects = find_node(&tree, "projects");
    assert_eq!(projects["state"], json!("waiting"), "{projects}");
    assert_eq!(projects["waiting_for"], json!("person"));
    assert_eq!(projects["waiting_detail"], json!("Which colour should I use?"));
    // Error wins over waiting below: an error in another folder stays the parent summary.
    assert_eq!(find_node(&tree, "root")["child_state"], json!("error"));

    let memory = rig.app.memory("alice").unwrap();
    let build = memory.ticket_create("alice", &scope, "projects", "Compile the release build", "", None, &person, now + 8).unwrap();
    let current = memory.ticket_get("alice", &scope, &question.id, now + 8).unwrap().ticket;
    memory.ticket_transition("alice", &scope, &question.id, TicketState::Waiting, current.version, &person, &Extras { waiting_on: &[build.id.clone()], ..Default::default() }, now + 9).unwrap();
    drop(memory);
    let _ = next(&mut alice).await;
    let (_, tree) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    let projects = find_node(&tree, "projects");
    assert_eq!(projects["state"], json!("waiting"), "{projects}");
    assert_eq!(projects["waiting_for"], json!("build"));
    assert_eq!(projects["waiting_detail"], json!("Compile the release build"));

    // A fresh runtime (a restarted process) closes a run left open and never shows it working.
    let memory = rig.app.memory("alice").unwrap();
    memory.bot_run_start("alice", "projects", None, "demo", None, now + 10).unwrap();
    drop(memory);
    let _ = next(&mut alice).await;
    let (_, tree) = web_get(&rig, &rig.alice, "/api/bots/v1/tree").await;
    assert_eq!(find_node(&tree, "projects")["state"], json!("working"));
    let restarted = arcula_server::router_with_bots(rig.app.clone(), Runtime::session());
    let (status, tree) = web_get_on(&restarted, &rig.alice, "/api/bots/v1/tree").await;
    assert_eq!(status, 200, "{tree}");
    let projects = find_node(&tree, "projects");
    assert_eq!(projects["state"], json!("error"), "{projects}");
    alice.close(None).await.ok();
}

