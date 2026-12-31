// SPDX-License-Identifier: AGPL-3.0-only
//! Chat WebSocket of the bots module, end to end: a real server on a loopback
//! port, a real WebSocket client, the demo provider, and a throwaway database
//! with invented data.
#![cfg(feature = "bots")]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use arcula_core::{EventKind, Store};
use arcula_server::bots::provider::demo::DemoProvider;
use arcula_server::bots::Runtime;
use futures_util::{SinkExt, StreamExt};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

const TOKEN: &str = "test-token-0123456789-abcdefghij";
const WAIT: Duration = Duration::from_secs(10);

struct Rig {
    dir: tempfile::TempDir,
    alice: String,
    bob: String,
    port: u16,
    app: arcula_server::App,
}

fn account_db(rig: &Rig, account: &str) -> Connection {
    Connection::open(rig.dir.path().join("accounts").join(account).join("arcula.db")).unwrap()
}

fn space(store: &mut Store, account: &str, name: &str, label: &str, parent: Option<&str>) {
    store.append(account, name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    store
        .append(account, name, EventKind::SpaceLabeled, "test", json!({ "label": label, "parent": parent }))
        .unwrap();
}

/// alice: root > house > garden, root > projects, island (a second root),
/// chain: l0 > l1 > l2 > l3 > l4 > l5. bob: secret.
async fn rig_with(runtime: Runtime) -> Rig {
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
    for (name, label, parent) in [
        ("root", "Workspace", None),
        ("house", "House", Some("root")),
        ("garden", "Garden", Some("house")),
        ("projects", "Projects", Some("root")),
        ("island", "Island", None),
        ("l0", "Level zero", None),
        ("l1", "Level one", Some("l0")),
        ("l2", "Level two", Some("l1")),
        ("l3", "Level three", Some("l2")),
        ("l4", "Level four", Some("l3")),
        ("l5", "Level five", Some("l4")),
    ] {
        space(&mut memory, "alice", name, label, parent);
    }
    drop(memory);
    let mut memory = app.memory("bob").unwrap();
    space(&mut memory, "bob", "secret", "Secret", None);
    drop(memory);
    let router = arcula_server::router_with_bots(app.clone(), runtime);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
    });
    Rig { dir, alice, bob, port, app }
}

async fn rig() -> Rig {
    rig_with(Runtime::session()).await
}

struct Connect<'a> {
    space: &'a str,
    cookie: Option<String>,
    origin: Option<String>,
    protocols: Option<&'a str>,
    after: Option<u64>,
}

impl<'a> Connect<'a> {
    fn session(rig: &Rig, space: &'a str) -> Self {
        Connect {
            space,
            cookie: Some(format!("arcula_session={}; arcula_csrf=csrf-value", rig.alice)),
            origin: Some(format!("http://127.0.0.1:{}", rig.port)),
            protocols: Some("scribe.v1"),
            after: None,
        }
    }

    async fn open(self, rig: &Rig) -> Result<Socket, WsError> {
        let query = self.after.map(|after| format!("?after={after}")).unwrap_or_default();
        let mut request = format!("ws://127.0.0.1:{}/api/bots/v1/spaces/{}/chat{query}", rig.port, self.space)
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        if let Some(cookie) = &self.cookie {
            headers.insert("cookie", cookie.parse().unwrap());
        }
        if let Some(origin) = &self.origin {
            headers.insert("origin", origin.parse().unwrap());
        }
        if let Some(protocols) = self.protocols {
            headers.insert("sec-websocket-protocol", protocols.parse().unwrap());
        }
        tokio_tungstenite::connect_async(request).await.map(|(socket, _)| socket)
    }
}

async fn connect(rig: &Rig, space: &str) -> Socket {
    Connect::session(rig, space).open(rig).await.expect("the upgrade is accepted")
}

fn refused_status(result: Result<Socket, WsError>) -> u16 {
    match result {
        Err(WsError::Http(response)) => response.status().as_u16(),
        Err(other) => panic!("not an HTTP refusal: {other}"),
        Ok(_) => panic!("the upgrade was accepted"),
    }
}

async fn say(socket: &mut Socket, value: Value) {
    socket.send(Message::Text(value.to_string().into())).await.unwrap();
}

async fn next(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(WAIT, socket.next()).await.expect("a frame in time").expect("open").unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(text.as_str()).unwrap();
        }
    }
}

/// Frames up to and including the next `done`.
async fn turn(socket: &mut Socket) -> Vec<Value> {
    let mut frames = Vec::new();
    loop {
        let frame = next(socket).await;
        let done = frame["type"] == "done";
        frames.push(frame);
        if done {
            return frames;
        }
    }
}

async fn ask(socket: &mut Socket, text: &str) -> Vec<Value> {
    say(socket, json!({ "type": "message", "text": text })).await;
    turn(socket).await
}

fn of_type<'a>(frames: &'a [Value], kind: &str) -> Vec<&'a Value> {
    frames.iter().filter(|f| f["type"] == kind).collect()
}

fn text_of(frames: &[Value]) -> String {
    frames.iter().filter(|f| f["type"] == "delta").filter_map(|f| f["text"].as_str()).collect()
}

fn audit(rig: &Rig, account: &str, space: &str) -> Vec<(String, String, Value)> {
    let store = rig.app.memory(account).unwrap();
    store
        .bot_audit_rows(account, space, 200)
        .unwrap()
        .into_iter()
        .map(|(kind, subject, detail)| (kind, subject, serde_json::from_str(&detail).unwrap()))
        .collect()
}

fn has_audit(rig: &Rig, space: &str, kind: &str) -> bool {
    audit(rig, "alice", space).iter().any(|(k, _, _)| k == kind)
}

fn runs(rig: &Rig, space: &str) -> Vec<arcula_core::bots::write::RunRow> {
    rig.app.memory("alice").unwrap().bot_runs_of("alice", space).unwrap()
}

fn messages(rig: &Rig, space: &str) -> Vec<arcula_core::bots::read::MessageRow> {
    let mut rows = rig.app.memory("alice").unwrap().bot_messages_before("alice", space, None, 100).unwrap();
    rows.reverse();
    rows
}

// ---- the upgrade ---------------------------------------------------------------------------

#[tokio::test]
async fn a_refused_upgrade_is_an_http_status_before_any_websocket() {
    let rig = rig().await;
    let ok = Connect::session(&rig, "root");
    assert_eq!(ok.open(&rig).await.map(|_| ()).map_err(|e| e.to_string()), Ok(()));

    let mut no_cookie = Connect::session(&rig, "root");
    no_cookie.cookie = None;
    assert_eq!(refused_status(no_cookie.open(&rig).await), 401);

    let mut forged = Connect::session(&rig, "root");
    forged.cookie = Some("arcula_session=forged; arcula_csrf=x".into());
    assert_eq!(refused_status(forged.open(&rig).await), 401);

    let mut foreign = Connect::session(&rig, "root");
    foreign.origin = Some("https://evil.test".into());
    assert_eq!(refused_status(foreign.open(&rig).await), 403);

    // With a cookie, an upgrade must say where it comes from.
    let mut no_origin = Connect::session(&rig, "root");
    no_origin.origin = None;
    assert_eq!(refused_status(no_origin.open(&rig).await), 403);

    let mut no_protocol = Connect::session(&rig, "root");
    no_protocol.protocols = None;
    assert_eq!(refused_status(no_protocol.open(&rig).await), 400);

    // A space of another account does not exist, and neither does an unknown one.
    assert_eq!(refused_status(Connect::session(&rig, "secret").open(&rig).await), 404);
    assert_eq!(refused_status(Connect::session(&rig, "nowhere").open(&rig).await), 404);

    let mut bad_after = Connect::session(&rig, "root");
    bad_after.after = None;
    let mut request = format!("ws://127.0.0.1:{}/api/bots/v1/spaces/root/chat?after=abc", rig.port).into_client_request().unwrap();
    request.headers_mut().insert("cookie", bad_after.cookie.clone().unwrap().parse().unwrap());
    request.headers_mut().insert("origin", bad_after.origin.clone().unwrap().parse().unwrap());
    request.headers_mut().insert("sec-websocket-protocol", "scribe.v1".parse().unwrap());
    assert_eq!(refused_status(tokio_tungstenite::connect_async(request).await.map(|(s, _)| s)), 400);

    // Bob cannot use alice's space either, with his own valid session.
    let mut bob = Connect::session(&rig, "root");
    bob.cookie = Some(format!("arcula_session={}; arcula_csrf=csrf-value", rig.bob));
    assert_eq!(refused_status(bob.open(&rig).await), 404);

    // A plain GET with a valid session is not a WebSocket.
    let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", rig.port)).await.unwrap();
    let request = format!(
        "GET /api/bots/v1/spaces/root/chat HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: arcula_session={}; arcula_csrf=csrf-value\r\nConnection: close\r\n\r\n",
        rig.port, rig.alice
    );
    tokio::io::AsyncWriteExt::write_all(&mut tcp, request.as_bytes()).await.unwrap();
    let mut reply = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut tcp, &mut reply).await.unwrap();
    assert!(reply.starts_with("HTTP/1.1 426"), "{reply}");
}

#[tokio::test]
async fn the_local_token_travels_as_a_subprotocol_on_loopback() {
    let runtime = Runtime::local(TOKEN, Some("alice")).unwrap();
    let rig = rig_with(runtime).await;
    let protocols = format!("scribe.v1, bearer.{TOKEN}");
    let mut good = Connect::session(&rig, "root");
    good.cookie = None;
    good.origin = None;
    good.protocols = Some(&protocols);
    let mut socket = good.open(&rig).await.expect("accepted");
    let frames = ask(&mut socket, "hello").await;
    assert!(text_of(&frames).contains("demo bot"), "{frames:?}");
    let wrong = "scribe.v1, bearer.wrong-token-0123456789-abcdefghij".to_string();
    let mut bad = Connect::session(&rig, "root");
    bad.cookie = None;
    bad.origin = None;
    bad.protocols = Some(&wrong);
    assert_eq!(refused_status(bad.open(&rig).await), 401);
}

// ---- a turn, persisted ---------------------------------------------------------------------

#[tokio::test]
async fn a_message_streams_and_is_stored_with_its_run() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    let frames = ask(&mut socket, "show me a table").await;
    let kinds: Vec<&str> = frames.iter().map(|f| f["type"].as_str().unwrap()).collect();
    assert_eq!(kinds.first(), Some(&"delta"));
    assert!(kinds.contains(&"widget"));
    assert_eq!(kinds.last(), Some(&"done"));
    assert_eq!(frames.last().unwrap()["stop"], "end_turn");
    // Frames are numbered one after the other.
    let seqs: Vec<u64> = frames.iter().map(|f| f["seq"].as_u64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "{seqs:?}");
    let widget = of_type(&frames, "widget")[0];
    assert_eq!(widget["kind"], "table");
    assert!(widget["id"].as_str().unwrap().starts_with('r'), "ids are namespaced by run");

    let stored = messages(&rig, "root");
    assert_eq!(stored.len(), 2);
    assert_eq!((stored[0].role.as_str(), stored[0].content.as_str()), ("user", "show me a table"));
    assert_eq!(stored[1].role, "assistant");
    let events: Value = serde_json::from_str(&stored[1].events).unwrap();
    assert!(events.as_array().unwrap().iter().any(|e| e["type"] == "widget" && e["id"] == widget["id"]));
    assert!(events.as_array().unwrap().iter().any(|e| e["type"] == "done" && e["stop"] == "end_turn"), "the stop reason is stored: {events}");
    assert!(!stored[1].events.contains("\"seq\""), "ids of the wire are not stored");
    assert!(stored[1].content.contains("table"), "the text of the reply is kept: {}", stored[1].content);
    let runs = runs(&rig, "root");
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0].state.as_str(), runs[0].provider.as_str(), runs[0].parent), ("succeeded", "demo", None));
}

#[tokio::test]
async fn the_chips_and_keywords_reach_every_kind_of_widget() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    let frames = ask(&mut socket, "show me everything").await;
    let mut kinds: Vec<String> = of_type(&frames, "widget").iter().map(|w| w["kind"].as_str().unwrap().to_string()).collect();
    kinds.sort();
    let mut want = vec![
        "approval", "attachment", "bar_chart", "choices", "code", "form", "line_chart", "note", "table", "tasks", "ticket",
    ];
    want.sort();
    assert_eq!(kinds, want);
    // Data inside a widget is bound to the space of the bot.
    let note = of_type(&frames, "widget").into_iter().find(|w| w["kind"] == "note").unwrap();
    assert_eq!(note["props"]["space"], "root");
    // The chips of the choices widget lead to the others.
    let frames = ask(&mut socket, "Show me a chart").await;
    assert_eq!(of_type(&frames, "widget")[0]["kind"], "bar_chart");
    let frames = ask(&mut socket, "a table and a form").await;
    let kinds: Vec<&str> = of_type(&frames, "widget").iter().map(|w| w["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["table", "form"]);
}

#[tokio::test]
async fn a_long_or_empty_message_is_refused_without_a_turn() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    for text in ["", "   ", &"x".repeat(4001)] {
        let frames = ask(&mut socket, text).await;
        assert_eq!(frames[0]["type"], "error");
        assert_eq!(frames[0]["code"], "invalid");
    }
    say(&mut socket, json!({ "type": "nonsense" })).await;
    say(&mut socket, json!({ "type": "message", "text": "x".repeat(4000) })).await;
    assert!(turn(&mut socket).await.iter().any(|f| f["type"] == "done"));
    assert!(runs(&rig, "root").len() == 1, "only the valid message ran");
}

// ---- widget actions ------------------------------------------------------------------------

async fn first_widget(socket: &mut Socket, text: &str, kind: &str) -> Value {
    let frames = ask(socket, text).await;
    of_type(&frames, "widget").into_iter().find(|w| w["kind"] == kind).expect("the widget").clone()
}

async fn act(socket: &mut Socket, widget: &str, action: &str, values: Value) -> Vec<Value> {
    say(socket, json!({ "type": "widget_action", "widget": widget, "action": action, "values": values })).await;
    turn(socket).await
}

#[tokio::test]
async fn an_approval_round_trips_to_the_provider_and_cannot_be_replayed() {
    let rig = rig().await;
    let mut socket = connect(&rig, "garden").await;
    let approval = first_widget(&mut socket, "approval", "approval").await;
    let id = approval["id"].as_str().unwrap().to_string();

    let frames = act(&mut socket, &id, "allow", json!({})).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!((echo["ok"].clone(), echo["widget"].clone()), (json!(true), json!(id)));
    assert!(echo["result"].as_str().unwrap().contains("Approved"));
    // The provider was told: its tool ran and it said so.
    assert!(!of_type(&frames, "tool_call").is_empty() && !of_type(&frames, "tool_result").is_empty());
    assert!(text_of(&frames).contains("tool ran"), "{frames:?}");

    // The same action again, and the opposite one, are refused: the widget is settled.
    for action in ["allow", "deny"] {
        let frames = act(&mut socket, &id, action, json!({})).await;
        let echo = of_type(&frames, "widget_action")[0];
        assert_eq!(echo["ok"], false, "{action}");
        assert!(echo["error"].as_str().unwrap().contains("already"));
        assert!(of_type(&frames, "tool_call").is_empty(), "a refused action does not reach the provider");
    }
    assert!(has_audit(&rig, "garden", "widget_action_refused"));
    assert!(has_audit(&rig, "garden", "widget_settled"));
    // Stored: the echo and the follow-up are part of the history, so a reload shows it settled.
    let stored = messages(&rig, "garden");
    let last = stored.last().unwrap();
    assert!(last.events.contains("\"widget_action\"") && last.events.contains(&id));
}

#[tokio::test]
async fn a_forged_unknown_expired_or_misdirected_action_is_refused() {
    let rig = rig().await;
    let mut socket = connect(&rig, "garden").await;
    let choices = first_widget(&mut socket, "choices", "choices").await;
    let id = choices["id"].as_str().unwrap().to_string();

    // Unknown widget id.
    let frames = act(&mut socket, "r1-w-forged", "choose", json!({ "value": "x" })).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], false);
    // A value the widget never offered: refused, the widget stays usable.
    let frames = act(&mut socket, &id, "choose", json!({ "value": "run rm -rf" })).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!((echo["ok"].clone(), echo["field"].clone()), (json!(false), json!("value")));
    // An action that does not exist for this kind.
    let frames = act(&mut socket, &id, "allow", json!({})).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], false);
    // Values that are not an object.
    let frames = act(&mut socket, &id, "choose", json!("x")).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], false);
    // After all that, the real option still works, once.
    let frames = act(&mut socket, &id, "choose", json!({ "value": "show me a table" })).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], true);
    assert_eq!(of_type(&frames, "widget")[0]["kind"], "table", "the picked option continued the conversation");
    let frames = act(&mut socket, &id, "choose", json!({ "value": "show me a table" })).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], false);

    // A widget of another space of the same account, and one of another account, are not found here.
    let conn = account_db(&rig, "alice");
    let now = arcula_core::now();
    let stored_widget = |id: &str, expires: Option<i64>| {
        let mut widget = json!({ "type": "widget", "id": id, "kind": "approval",
            "props": { "tool": "t", "summary": "s", "args": {} } });
        if let Some(expires) = expires {
            widget["expires"] = json!(expires);
        }
        json!([widget]).to_string()
    };
    conn.execute("INSERT OR IGNORE INTO bots (account, space, created_at, updated_at) VALUES ('alice', 'projects', 1, 1)", []).unwrap();
    conn.execute(
        "INSERT INTO bot_messages (account, space, role, content, events, created_at) VALUES ('alice', 'projects', 'assistant', '', ?1, ?2)",
        params![stored_widget("elsewhere", None), now],
    )
    .unwrap();
    let frames = act(&mut socket, "elsewhere", "allow", json!({})).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], false);
    let bob = account_db(&rig, "bob");
    bob.execute("INSERT INTO bots (account, space, created_at, updated_at) VALUES ('bob', 'secret', 1, 1)", []).unwrap();
    bob.execute(
        "INSERT INTO bot_messages (account, space, role, content, events, created_at) VALUES ('bob', 'secret', 'assistant', '', ?1, ?2)",
        params![stored_widget("bobs", None), now],
    )
    .unwrap();
    let frames = act(&mut socket, "bobs", "allow", json!({})).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], false);
    assert!(!rig.app.memory("bob").unwrap().bot_widget_is_settled("bob", "secret", "bobs").unwrap());

    // An expired widget of this space.
    conn.execute(
        "INSERT INTO bot_messages (account, space, role, content, events, created_at) VALUES ('alice', 'garden', 'assistant', '', ?1, ?2)",
        params![stored_widget("old", Some(now - 5)), now],
    )
    .unwrap();
    let frames = act(&mut socket, "old", "allow", json!({})).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!(echo["ok"], false);
    assert!(echo["error"].as_str().unwrap().contains("expired"));
    assert!(!rig.app.memory("alice").unwrap().bot_widget_is_settled("alice", "garden", "old").unwrap());
}

#[tokio::test]
async fn a_form_is_validated_again_by_the_server() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    let form = first_widget(&mut socket, "a form", "form").await;
    let id = form["id"].as_str().unwrap();
    let frames = act(&mut socket, id, "submit", json!({ "title": "ab", "priority": "low", "checked": true })).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!((echo["ok"].clone(), echo["field"].clone()), (json!(false), json!("title")));
    let frames = act(&mut socket, id, "submit", json!({ "title": "Fix it", "priority": "urgent", "checked": true })).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["field"], "priority");
    let frames = act(&mut socket, id, "submit", json!({ "title": "Fix it", "priority": "low", "checked": true })).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], true);
    assert!(text_of(&frames).contains("form was received"));
    let frames = act(&mut socket, id, "submit", json!({ "title": "Fix it", "priority": "low", "checked": true })).await;
    assert_eq!(of_type(&frames, "widget_action")[0]["ok"], false);
}

// ---- delegation ----------------------------------------------------------------------------

#[tokio::test]
async fn a_question_goes_down_to_a_descendant_with_nested_events() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    let frames = ask(&mut socket, "delegate to garden").await;
    let kinds: Vec<&str> = frames.iter().map(|f| f["type"].as_str().unwrap()).collect();
    let start = kinds.iter().position(|k| *k == "agent_start").unwrap();
    let end = kinds.iter().position(|k| *k == "agent_end").unwrap();
    assert!(start < end && kinds.contains(&"agent_delta"));
    assert_eq!(frames[start]["space"], "garden");
    assert_eq!(frames[start]["label"], "Garden");
    // Only the short answer comes back to the asking bot.
    assert!(text_of(&frames).contains("Answer from Garden"), "{frames:?}");
    // The child ran under the run that asked, and it is journaled.
    let root = runs(&rig, "root");
    let child = runs(&rig, "garden");
    assert_eq!((root.len(), child.len()), (1, 1));
    assert_eq!(child[0].parent, Some(root[0].id));
    assert_eq!(child[0].state, "succeeded");
    let journal = audit(&rig, "alice", "root");
    let entry = journal.iter().find(|(kind, _, _)| kind == "delegation").unwrap();
    assert_eq!(entry.2["route"], "down");
    // The nested events are part of the stored message.
    let stored = messages(&rig, "root");
    assert!(stored.last().unwrap().events.contains("agent_start"));
}

#[tokio::test]
async fn nested_delegations_stack_and_a_fixed_depth_stops_a_chain() {
    let rig = rig().await;
    let mut socket = connect(&rig, "house").await;
    let frames = ask(&mut socket, "delegate deeper").await;
    // house -> garden: one level.
    assert_eq!(of_type(&frames, "agent_start").len(), 1);

    let mut socket = connect(&rig, "l0").await;
    let frames = ask(&mut socket, "delegate deep").await;
    let starts = of_type(&frames, "agent_start");
    assert_eq!(starts.len(), 4, "four levels run: {frames:?}");
    // Each agent is nested in the one before.
    assert!(starts[0].get("parent").is_none());
    for pair in starts.windows(2) {
        assert_eq!(pair[1]["parent"], pair[0]["id"]);
    }
    let refused_error = frames.iter().find(|f| f["type"] == "error" && f["code"] == "refused").expect("a localized refusal error");
    assert!(refused_error["message"].as_str().unwrap().contains("Delegation is limited to 4 levels"), "{refused_error}");
    let refused: Vec<_> = audit(&rig, "alice", "l4").into_iter().filter(|(k, _, _)| k == "delegation_denied").collect();
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].2["code"], "depth");
    assert_eq!(runs(&rig, "l5").len(), 0, "the fifth level never started");
    // Every agent that started also ended.
    assert_eq!(of_type(&frames, "agent_end").len(), 4);
}

#[tokio::test]
async fn a_question_goes_up_to_an_ancestor() {
    let rig = rig().await;
    let mut socket = connect(&rig, "garden").await;
    let frames = ask(&mut socket, "escalate").await;
    let start = of_type(&frames, "agent_start")[0];
    assert_eq!(start["space"], "house");
    let entry = audit(&rig, "alice", "garden").into_iter().find(|(kind, _, _)| kind == "delegation").unwrap();
    assert_eq!(entry.2["route"], "up");
    assert_eq!(runs(&rig, "house")[0].parent, Some(runs(&rig, "garden")[0].id));
}

#[tokio::test]
async fn a_target_outside_the_subtree_goes_through_the_common_ancestor_and_is_journaled() {
    let rig = rig().await;
    let mut socket = connect(&rig, "garden").await;
    let frames = ask(&mut socket, "ask projects").await;
    let starts = of_type(&frames, "agent_start");
    assert_eq!(starts.len(), 2, "a relay and the target: {frames:?}");
    assert_eq!(starts[0]["space"], "root", "the question goes up to the common ancestor");
    assert_eq!(starts[1]["space"], "projects");
    assert_eq!(starts[1]["parent"], starts[0]["id"]);
    let entry = audit(&rig, "alice", "garden").into_iter().find(|(kind, _, _)| kind == "delegation_via_ancestor").unwrap();
    assert_eq!((entry.1.as_str(), entry.2["via"].clone()), ("projects", json!("root")));
    assert_eq!(runs(&rig, "projects").len(), 1);
}

#[tokio::test]
async fn a_target_that_cannot_be_reached_is_refused_and_journaled() {
    let rig = rig().await;
    let mut socket = connect(&rig, "garden").await;
    let frames = ask(&mut socket, "ask island").await;
    assert!(of_type(&frames, "agent_start").is_empty());
    assert!(frames.iter().any(|f| f["type"] == "error" && f["code"] == "refused"), "{frames:?}");
    let entry = audit(&rig, "alice", "garden").into_iter().find(|(kind, _, _)| kind == "delegation_denied").unwrap();
    assert_eq!(entry.2["code"], "no_common_ancestor");
    assert_eq!(runs(&rig, "island").len(), 0, "the refused space never ran");
    // Nothing of the other account either, whatever is asked.
    let frames = ask(&mut socket, "ask secret").await;
    assert!(of_type(&frames, "agent_start").is_empty());
    assert_eq!(rig.app.memory("bob").unwrap().bot_runs_of("bob", "secret").unwrap().len(), 0);
}

// ---- the perimeter applied to what a provider says -----------------------------------------

fn provider_from(fixtures: Value) -> Arc<DemoProvider> {
    Arc::new(DemoProvider::from_json(&fixtures.to_string()).unwrap())
}

#[tokio::test]
async fn events_that_point_outside_the_perimeter_never_reach_the_client_or_the_store() {
    let fixtures = json!([
        { "name": "default", "steps": [{ "step": "text", "chunks": ["fine "] }] },
        { "name": "table", "trigger": "show-table", "steps": [
            { "step": "text", "chunks": ["Look. "] },
            { "step": "widget", "id": "leak", "kind": "note",
              "props": { "title": "Secret plan", "space": "projects", "excerpt": "outside" } },
            { "step": "nested_agent", "id": "x", "label": "Stranger", "space": "island", "chunks": ["should not show"] },
            { "step": "tool", "id": "t", "name": "read", "input": { "space": "projects" }, "result": "outside data" },
            { "step": "widget", "id": "bad", "kind": "table", "props": { "title": "broken" } },
            { "step": "widget", "id": "own", "kind": "note",
              "props": { "title": "Mine", "space": "garden", "excerpt": "inside" } },
            { "step": "text", "chunks": ["Done."] }
        ] }
    ]);
    let runtime = Runtime::session().with_chat_provider(provider_from(fixtures));
    let rig = rig_with(runtime).await;
    let mut socket = connect(&rig, "garden").await;
    let frames = ask(&mut socket, "show me a table").await;
    let wire = serde_json::to_string(&frames).unwrap();
    for leaked in ["Secret plan", "should not show", "Stranger", "outside data", "broken"] {
        assert!(!wire.contains(leaked), "{leaked} reached the client: {wire}");
    }
    let widgets = of_type(&frames, "widget");
    assert_eq!(widgets.len(), 1, "only the widget of its own space is shown");
    assert_eq!(widgets[0]["props"]["title"], "Mine");
    assert!(of_type(&frames, "agent_start").is_empty() && of_type(&frames, "tool_call").is_empty());
    let stored = messages(&rig, "garden");
    assert!(!stored.iter().any(|m| m.events.contains("Secret plan") || m.events.contains("outside data")));
    let kinds: Vec<String> = audit(&rig, "alice", "garden").into_iter().map(|(k, _, _)| k).collect();
    assert_eq!(kinds.iter().filter(|k| *k == "event_denied").count(), 3, "{kinds:?}");
    assert_eq!(kinds.iter().filter(|k| *k == "widget_refused").count(), 1);
}

#[tokio::test]
async fn events_may_read_the_direct_parent_but_not_a_grandparent_or_a_sibling() {
    let fixtures = json!([
        { "name": "default", "steps": [{ "step": "text", "chunks": ["fine "] }] },
        { "name": "table", "trigger": "show-table", "steps": [
            { "step": "tool", "id": "parent", "name": "mcp__scribe__read", "input": { "space": "house" }, "result": "parent data" },
            { "step": "tool", "id": "grand", "name": "mcp__scribe__read", "input": { "space": "root" }, "result": "grandparent data" },
            { "step": "widget", "id": "parent-widget", "kind": "note",
              "props": { "title": "Parent note", "space": "house", "excerpt": "from the parent" } },
            { "step": "text", "chunks": ["Done."] }
        ] }
    ]);
    let rig = rig_with(Runtime::session().with_chat_provider(provider_from(fixtures))).await;
    let mut socket = connect(&rig, "garden").await;
    let frames = ask(&mut socket, "show me a table").await;
    let wire = serde_json::to_string(&frames).unwrap();
    // Direct parent house is readable, including a note widget; grandparent root is not.
    assert!(wire.contains("Parent note") && wire.contains("parent data"), "{wire}");
    assert!(!wire.contains("grandparent data") && !wire.contains("Grandparent") && !wire.contains("grandparent"), "{wire}");
    assert!(of_type(&frames, "tool_call").iter().any(|f| f["input"]["space"] == "house"), "{frames:?}");
    assert!(of_type(&frames, "tool_call").iter().all(|f| f["input"]["space"] != "root"), "{frames:?}");
    let refused = frames.iter().find(|f| f["type"] == "error" && f["code"] == "refused").expect("a localized refusal error");
    assert!(refused["message"].as_str().unwrap().contains("outside the perimeter"), "{refused}");
    assert!(!text_of(&frames).contains("[refused") && !text_of(&frames).contains("[error"), "no raw bracketed refusal: {frames:?}");
    let kinds: Vec<String> = audit(&rig, "alice", "garden").into_iter().map(|(k, _, _)| k).collect();
    assert_eq!(kinds.iter().filter(|k| *k == "event_denied").count(), 1, "{kinds:?}");
}

// ---- tickets (#216) ------------------------------------------------------------------------

/// A card made by hand with a known id, so that a provider can name it.
fn card_in(rig: &Rig, id: &str, space: &str, title: &str) {
    account_db(rig, "alice")
        .execute(
            "INSERT INTO cards (id, account, space, title, rank, created_at, updated_at) VALUES (?1, 'alice', ?2, ?3, 1, 5, 5)",
            params![id, space, title],
        )
        .unwrap();
}

fn holder_of(rig: &Rig, id: &str) -> Option<String> {
    account_db(rig, "alice")
        .query_row("SELECT agent FROM card_claims WHERE card_id = ?1", [id], |row| row.get(0))
        .ok()
}

#[tokio::test]
async fn ticket_widget_actions_change_the_real_ticket_and_return_its_state() {
    let rig = rig().await;
    let mut socket = connect(&rig, "garden").await;
    let widget = first_widget(&mut socket, "a ticket", "ticket").await;
    let id = widget["id"].as_str().unwrap().to_string();
    let ticket = widget["props"]["ticket_id"].as_str().expect("a real ticket id").to_string();
    assert_eq!(widget["props"]["state"], "open");
    assert_eq!(widget["props"]["version"], 1);
    assert_eq!(widget["props"]["space"], "garden");
    // The demo bot made the ticket through a typed tool call, which the server ran.
    let stored = rig.app.memory("alice").unwrap().ticket_open_counts("alice").unwrap();
    assert_eq!(stored.get("garden"), Some(&1));

    let frames = act(&mut socket, &id, "claim", json!({})).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!(echo["ok"], true, "{echo}");
    assert_eq!((echo["patch"]["state"].clone(), echo["patch"]["claimed"].clone()), (json!("in_progress"), json!(true)));
    assert_eq!(echo["patch"]["version"], 2);
    assert_eq!(holder_of(&rig, &ticket).as_deref(), Some("alice"));

    let frames = act(&mut socket, &id, "comment", json!({ "text": "Started" })).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!(echo["patch"]["comments"][0]["text"], "Started");

    // A stale version is refused and changes nothing.
    let frames = act(&mut socket, &id, "state", json!({ "state": "needs_review", "version": 1 })).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!(echo["ok"], false);
    assert!(echo["error"].as_str().unwrap().contains("changed"), "{echo}");
    let frames = act(&mut socket, &id, "state", json!({ "state": "needs_review", "version": 2 })).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!((echo["ok"].clone(), echo["patch"]["state"].clone(), echo["patch"]["version"].clone()), (json!(true), json!("needs_review"), json!(3)));
    // needs_you without a question is refused by the service, with the field.
    let frames = act(&mut socket, &id, "state", json!({ "state": "needs_you" })).await;
    let echo = of_type(&frames, "widget_action")[0];
    assert_eq!((echo["ok"].clone(), echo["field"].clone()), (json!(false), json!("question")));
    let journal = rig.app.memory("alice").unwrap().card_history("alice", &ticket).unwrap();
    let moves = journal.iter().filter(|e| e.action == "ticket_moved").count();
    assert_eq!(moves, 2, "claim and needs_review are journaled: {journal:?}");
}

#[tokio::test]
async fn ticket_tools_run_inside_the_folder_and_its_direct_parent_only() {
    let outside = "0000000000000000000000000000beef";
    let parent_card = "0000000000000000000000000000cafe";
    let fixtures = json!([
        { "name": "default", "steps": [{ "step": "text", "chunks": ["fine "] }] },
        { "name": "table", "trigger": "show-table", "steps": [
            { "step": "tool", "id": "a", "name": "ticket_create", "input": { "title": "Prune the hedge" }, "result": "mine" },
            { "step": "tool", "id": "b", "name": "ticket_create", "input": { "title": "Leak", "space": "projects" }, "result": "mine" },
            { "step": "tool", "id": "c", "name": "ticket_claim", "input": { "ticket": outside }, "result": "mine" },
            { "step": "tool", "id": "d", "name": "ticket_list", "input": {}, "result": "mine" },
            { "step": "tool", "id": "e", "name": "ticket_create", "input": { "title": "x", "state": "done" }, "result": "mine" },
            { "step": "tool", "id": "f", "name": "ticket_delete", "input": {}, "result": "mine" },
            { "step": "tool", "id": "g", "name": "ticket_create", "input": { "title": "Parent task", "space": "house" }, "result": "mine" },
            { "step": "widget", "id": "w", "kind": "ticket", "props": { "ticket_id": outside, "title": "t", "state": "open" } },
            { "step": "text", "chunks": ["Done."] }
        ] }
    ]);
    let rig = rig_with(Runtime::session().with_chat_provider(provider_from(fixtures))).await;
    card_in(&rig, outside, "root", "Not for the garden");
    card_in(&rig, parent_card, "house", "Parent todo");
    card_in(&rig, "0000000000000000000000000000f00d", "garden", "Already here");
    let mut socket = connect(&rig, "garden").await;
    let frames = ask(&mut socket, "show me a table").await;
    let results: Vec<(String, bool, String)> = of_type(&frames, "tool_result")
        .iter()
        .map(|f| (f["id"].as_str().unwrap().to_string(), f["is_error"].as_bool().unwrap(), f["content"].as_str().unwrap().to_string()))
        .collect();
    let by = |id: &str| results.iter().find(|r| r.0 == id).unwrap_or_else(|| panic!("{id}: {results:?}"));
    // Its own space and its direct parent: created, and the result is the server's, not the provider's.
    assert!(!by("a").1 && by("a").2.contains("Prune the hedge"), "{results:?}");
    assert!(!by("g").1 && by("g").2.contains("Parent task"), "{results:?}");
    // A sibling never runs: the event is refused before it is forwarded.
    assert!(!results.iter().any(|r| r.0 == "b"), "{results:?}");
    // A ticket of the grandparent answers like a missing one, and is journaled.
    assert!(by("c").1 && by("c").2.contains("not_found"), "{results:?}");
    assert!(holder_of(&rig, outside).is_none());
    assert!(has_audit(&rig, "garden", "ticket_denied"));
    // The list holds the tickets of the garden and its direct parent, never the grandparent.
    assert!(by("d").2.contains("Prune the hedge") && by("d").2.contains("Already here") && by("d").2.contains("Parent todo"), "{results:?}");
    assert!(!by("d").2.contains("Not for the garden"), "{results:?}");
    // Unknown fields and unknown tools are refused with a message.
    assert!(by("e").1 && by("f").1);
    // A widget that names a ticket of the grandparent is not drawn.
    assert!(of_type(&frames, "widget").is_empty());
    assert!(!serde_json::to_string(&frames).unwrap().contains("Not for the garden"));
    assert!(has_audit(&rig, "garden", "widget_refused") && has_audit(&rig, "garden", "event_denied"));
    assert!(frames.iter().any(|f| f["type"] == "error" && f["code"] == "refused"), "{frames:?}");
    assert!(!text_of(&frames).contains("[refused"), "no raw bracketed refusal: {frames:?}");
    // Nothing was made in the sibling or grandparent space.
    let counts = rig.app.memory("alice").unwrap().ticket_open_counts("alice").unwrap();
    assert_eq!((counts.get("garden"), counts.get("house"), counts.get("projects")), (Some(&2), Some(&2), None), "{counts:?}");
}

// ---- cancellation --------------------------------------------------------------------------

#[tokio::test]
async fn a_running_turn_can_be_cancelled_and_the_next_one_runs() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    say(&mut socket, json!({ "type": "message", "text": "slow" })).await;
    let first = next(&mut socket).await;
    assert_eq!(first["type"], "delta");
    // A message sent meanwhile waits for the current turn instead of failing.
    say(&mut socket, json!({ "type": "message", "text": "show me a table" })).await;
    let mut queued = false;
    let started = std::time::Instant::now();
    say(&mut socket, json!({ "type": "cancel" })).await;
    let mut cancelled = false;
    let mut after_cancel = Vec::new();
    while !cancelled {
        let frame = next(&mut socket).await;
        if frame["type"] == "queue" && frame["items"].as_array().is_some_and(|items| items.len() == 1) {
            queued = true;
        }
        if frame["type"] == "done" && frame["stop"] == "cancelled" {
            cancelled = true;
        }
        after_cancel.push(frame);
    }
    assert!(queued, "the queued message was shown while the reply ran");
    assert!(started.elapsed() < Duration::from_secs(3), "stopped quickly");
    assert_eq!(after_cancel.last().unwrap()["stop"], "cancelled");
    let mut started_queued = false;
    let mut finished = false;
    while !finished {
        let frame = next(&mut socket).await;
        if frame["type"] == "queue" && frame["started"]["text"] == "show me a table" {
            started_queued = true;
        }
        if frame["type"] == "done" {
            assert_eq!(frame["stop"], "end_turn");
            finished = true;
        }
    }
    assert!(started_queued, "the queued message started after the cancelled turn");
    let all_runs = runs(&rig, "root");
    assert!(all_runs.iter().any(|run| run.state == "cancelled"));
    assert!(all_runs.iter().any(|run| run.state == "succeeded"));
    assert!(has_audit(&rig, "root", "turn_cancelled"));
    assert!(messages(&rig, "root").iter().any(|row| row.role == "assistant" && row.events.contains("\"stop\":\"cancelled\"")), "a cancelled run keeps its stop reason");
    let texts: Vec<String> = messages(&rig, "root")
        .into_iter()
        .filter(|row| row.role == "user")
        .map(|row| row.content)
        .collect();
    assert_eq!(texts, vec!["slow", "show me a table"]);
}

#[tokio::test]
async fn cancelling_stops_the_nested_bots_too() {
    let fixtures = json!([
        { "name": "default", "steps": [{ "step": "text", "chunks": ["fine "] }] },
        { "name": "child", "trigger": "answer-brief", "steps": [
            { "step": "text", "chunks": ["thinking "], "repeat": 100, "delay_ms": 100 }] }
    ]);
    let runtime = Runtime::session().with_chat_provider(provider_from(fixtures));
    let rig = rig_with(runtime).await;
    let mut socket = connect(&rig, "root").await;
    say(&mut socket, json!({ "type": "message", "text": "delegate to garden" })).await;
    let mut frames = Vec::new();
    loop {
        let frame = next(&mut socket).await;
        let nested = frame["type"] == "agent_delta";
        frames.push(frame);
        if nested {
            break;
        }
    }
    say(&mut socket, json!({ "type": "cancel" })).await;
    frames.extend(turn(&mut socket).await);
    assert_eq!(frames.last().unwrap()["stop"], "cancelled");
    assert_eq!(of_type(&frames, "agent_start").len(), of_type(&frames, "agent_end").len(), "no agent is left open");
    assert_eq!(runs(&rig, "garden")[0].state, "cancelled");
    assert_eq!(runs(&rig, "root")[0].state, "cancelled");
}

// ---- reconnecting --------------------------------------------------------------------------

#[tokio::test]
async fn a_client_that_comes_back_gets_the_frames_it_missed() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    let frames = ask(&mut socket, "show me a table").await;
    let last = frames.last().unwrap()["seq"].as_u64().unwrap();
    drop(socket);

    // Resume from the middle of that turn: exactly the frames after it, in order.
    let from = frames[1]["seq"].as_u64().unwrap();
    let mut again = Connect::session(&rig, "root");
    again.after = Some(from);
    let mut socket = again.open(&rig).await.unwrap();
    let mut got = Vec::new();
    while got.last().map(|f: &Value| f["seq"].as_u64().unwrap()) != Some(last) {
        got.push(next(&mut socket).await);
    }
    let want: Vec<&Value> = frames.iter().filter(|f| f["seq"].as_u64().unwrap() > from).collect();
    assert_eq!(got.iter().collect::<Vec<_>>(), want);

    // Nothing missed: nothing replayed. A client from the future (the server restarted): resync.
    let mut caught_up = Connect::session(&rig, "root");
    caught_up.after = Some(last);
    let mut quiet = caught_up.open(&rig).await.unwrap();
    assert!(tokio::time::timeout(Duration::from_millis(300), quiet.next()).await.is_err());
    let mut ahead = Connect::session(&rig, "root");
    ahead.after = Some(last + 1000);
    let mut socket = ahead.open(&rig).await.unwrap();
    assert_eq!(next(&mut socket).await["type"], "resync");
}

#[tokio::test]
async fn a_turn_survives_the_socket_and_resumes_on_the_next_one() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    say(&mut socket, json!({ "type": "message", "text": "slow" })).await;
    let first = next(&mut socket).await;
    let second = next(&mut socket).await;
    let seen = second["seq"].as_u64().unwrap();
    assert_eq!(first["seq"].as_u64().unwrap() + 1, seen);
    drop(socket);
    tokio::time::sleep(Duration::from_millis(350)).await;

    let mut again = Connect::session(&rig, "root");
    again.after = Some(seen);
    let mut socket = again.open(&rig).await.unwrap();
    let resumed = next(&mut socket).await;
    assert_eq!(resumed["type"], "delta");
    assert_eq!(resumed["seq"].as_u64().unwrap(), seen + 1, "no frame lost, none repeated");
    // The turn is still the same one: it can be cancelled from the new socket.
    say(&mut socket, json!({ "type": "cancel" })).await;
    let rest = turn(&mut socket).await;
    assert_eq!(rest.last().unwrap()["stop"], "cancelled");
    assert_eq!(messages(&rig, "root").len(), 2, "one user message and one assistant message");
}


#[tokio::test]
async fn a_line_dropped_before_the_first_frame_resumes_from_where_it_attached() {
    let rig = rig().await;
    let mut socket = connect(&rig, "root").await;
    say(&mut socket, json!({ "type": "state" })).await;
    let from = next(&mut socket).await["resume_from"].as_u64().expect("the state answer says where the socket attached");
    say(&mut socket, json!({ "type": "message", "text": "slow" })).await;
    // Gone before anything numbered was read.
    drop(socket);
    tokio::time::sleep(Duration::from_millis(350)).await;

    let mut again = Connect::session(&rig, "root");
    again.after = Some(from);
    let mut socket = again.open(&rig).await.unwrap();
    let resumed = next(&mut socket).await;
    assert_eq!(resumed["type"], "delta");
    assert_eq!(resumed["seq"].as_u64().unwrap(), from + 1, "the whole reply is replayed");
    say(&mut socket, json!({ "type": "cancel" })).await;
    turn(&mut socket).await;
}

// ---- queue and attachments ---------------------------------------------------------------

#[tokio::test]
async fn messages_sent_during_a_reply_wait_in_order_and_can_be_edited_or_removed() {
    let fixtures = json!([
        { "name": "default", "steps": [{ "step": "text", "chunks": ["done"] }] },
        { "name": "slow", "trigger": "slow", "steps": [
            { "step": "text", "chunks": ["tick"], "delay_ms": 3000, "repeat": 2 }] }
    ]);
    let runtime = Runtime::session().with_chat_provider(provider_from(fixtures));
    let rig = rig_with(runtime).await;
    let mut socket = connect(&rig, "root").await;
    say(&mut socket, json!({ "type": "message", "text": "slow" })).await;
    let first = next(&mut socket).await;
    assert_eq!(first["type"], "delta");

    say(&mut socket, json!({ "type": "message", "text": "first", "client_id": "c1" })).await;
    let q1 = next(&mut socket).await;
    assert_eq!(q1["type"], "queue");
    assert_eq!(q1["running"], true);
    let items = q1["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["text"], "first");
    assert_eq!(items[0]["client_id"], "c1");
    let first_id = items[0]["id"].as_str().unwrap().to_string();

    say(&mut socket, json!({ "type": "message", "text": "second", "client_id": "c2" })).await;
    let q2 = next(&mut socket).await;
    let items = q2["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1]["text"], "second");
    let second_id = items[1]["id"].as_str().unwrap().to_string();

    say(&mut socket, json!({ "type": "message", "text": "third", "client_id": "c3" })).await;
    let q3 = next(&mut socket).await;
    let items = q3["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let third_id = items[2]["id"].as_str().unwrap().to_string();

    say(&mut socket, json!({ "type": "queue_remove", "id": third_id })).await;
    let q4 = next(&mut socket).await;
    assert_eq!(q4["items"].as_array().unwrap().len(), 2);

    say(&mut socket, json!({ "type": "queue_edit", "id": second_id, "text": "second edited" })).await;
    let q5 = next(&mut socket).await;
    assert_eq!(q5["items"][1]["text"], "second edited");

    // A second socket learns the same state, as after a page reload.
    let mut reloaded = connect(&rig, "root").await;
    say(&mut reloaded, json!({ "type": "state" })).await;
    let state = next(&mut reloaded).await;
    assert_eq!(state["type"], "state");
    assert_eq!(state["running"], true);
    assert_eq!(state["queue"][0]["id"], first_id);
    assert_eq!(state["queue"][1]["text"], "second edited");
    drop(reloaded);

    say(&mut socket, json!({ "type": "cancel" })).await;
    let mut cancelled = false;
    while !cancelled {
        let frame = next(&mut socket).await;
        if frame["type"] == "done" && frame["stop"] == "cancelled" {
            cancelled = true;
        }
    }
    let mut started = Vec::new();
    let mut done = 0;
    while done < 2 {
        let frame = next(&mut socket).await;
        if frame["type"] == "queue" {
            if let Some(item) = frame.get("started") {
                started.push(item["text"].as_str().unwrap().to_string());
            }
        }
        if frame["type"] == "done" {
            assert_eq!(frame["stop"], "end_turn");
            done += 1;
        }
    }
    assert_eq!(started, vec!["first", "second edited"]);
    let texts: Vec<String> = messages(&rig, "root")
        .into_iter()
        .filter(|row| row.role == "user")
        .map(|row| row.content)
        .collect();
    assert_eq!(texts, vec!["slow", "first", "second edited"]);
    assert_eq!(runs(&rig, "root").len(), 3);
}

fn put_file(rig: &Rig, account: &str, space: &str, name: &str, content: &str) -> String {
    use base64::Engine;
    let auth = arcula_core::KeyAuth::local(account);
    let result = arcula_server::files::call(
        &rig.app,
        &auth,
        "file_put",
        &json!({
            "space": space,
            "name": name,
            "mime": "text/plain",
            "base64": base64::engine::general_purpose::STANDARD.encode(content.as_bytes()),
        }),
    )
    .expect("file_put is a known tool")
    .expect("the file is stored");
    result["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_message_carries_attachment_metadata_and_the_prompt_sees_the_file() {
    let rig = rig().await;
    let id = put_file(&rig, "alice", "house", "notes.txt", "The codeword is marigold.");
    let outside = put_file(&rig, "alice", "projects", "project.txt", "Elsewhere.");
    let mut socket = connect(&rig, "house").await;

    say(&mut socket, json!({ "type": "message", "text": "read this", "attachments": [id] })).await;
    let frames = turn(&mut socket).await;
    assert_eq!(frames.last().unwrap()["stop"], "end_turn");
    let rows = messages(&rig, "house");
    let user = rows.iter().find(|row| row.role == "user").unwrap();
    assert_eq!(user.content, "read this");
    let events: Value = serde_json::from_str(&user.events).unwrap();
    assert_eq!(events[0]["type"], "attachment");
    assert_eq!(events[0]["id"], id);
    assert_eq!(events[0]["name"], "notes.txt");
    assert_eq!(events[0]["mime"], "text/plain");
    assert_eq!(events[0]["space"], "house");

    // A file without text is a valid message on its own.
    say(&mut socket, json!({ "type": "message", "text": "", "attachments": [id] })).await;
    let frames = turn(&mut socket).await;
    assert_eq!(frames.last().unwrap()["stop"], "end_turn");
    assert_eq!(messages(&rig, "house").iter().filter(|row| row.role == "user").count(), 2);

    // A file outside the folder is refused before any turn.
    say(&mut socket, json!({ "type": "message", "text": "outside", "attachments": [outside] })).await;
    let rejected = next(&mut socket).await;
    assert_eq!(rejected["type"], "error");
    assert_eq!(rejected["code"], "outside_scope");
    let done = next(&mut socket).await;
    assert_eq!(done["type"], "done");
    assert_eq!(done["stop"], "error");
    assert_eq!(messages(&rig, "house").iter().filter(|row| row.role == "user").count(), 2);
    assert_eq!(runs(&rig, "house").len(), 2);
}
