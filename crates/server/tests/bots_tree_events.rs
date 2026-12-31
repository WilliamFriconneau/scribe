// SPDX-License-Identifier: AGPL-3.0-only
//! Live folder-tree channel (#336): one event per folder write, whatever the entry point,
//! with no folder data in the frame, scoped to the account and reusable after a reconnect.
#![cfg(feature = "bots")]

use std::net::SocketAddr;
use std::time::Duration;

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
    let response = rig.router.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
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
async fn a_note_written_by_any_handle_is_announced_without_content() {
    let rig = rig().await;
    let mut alice = connect(&rig, &rig.alice, None).await.expect("alice opens");
    let mut bob = connect(&rig, &rig.bob, None).await.expect("bob opens");

    // A plain handle on the database, with no write hook: what another process does.
    let mut other = Store::open(rig._dir.path().join("accounts/alice/arcula.db")).unwrap();
    other
        .append("alice", "house", EventKind::NoteCreated, "test", json!({ "id": "n1", "text": "Invented note" }))
        .unwrap();
    assert_eq!(next(&mut alice).await, json!({ "type": "notes" }));
    mcp(&rig, "remember", json!({ "space": "projects", "text": "Invented second note" }));
    assert_eq!(next(&mut alice).await, json!({ "type": "notes" }));
    // One frame per change, and none for the other account.
    assert!(tokio::time::timeout(Duration::from_millis(4500), alice.next()).await.is_err());
    assert!(tokio::time::timeout(Duration::from_millis(250), bob.next()).await.is_err());
}
