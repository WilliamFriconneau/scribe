// SPDX-License-Identifier: AGPL-3.0-only
//! The registry of MCP servers (#265, #270) end to end: a real server on a loopback port, a real
//! WebSocket client, the demo provider, the sandbox launcher and a tiny fake MCP server over STDIO
//! (`scribe-fake-mcp`, written for these tests). Invented data only.
//!
//! The STDIO tests need the sandbox (Landlock and seccomp). When the kernel lacks it each test
//! prints `SKIPPED`; set `SCRIBE_REQUIRE_SANDBOX_TESTS=1` to make that a failure.
#![cfg(all(feature = "bots", target_os = "linux"))]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use arcula_core::{EventKind, Store};
use arcula_server::bots::sandbox::{probe, Availability};
use arcula_server::bots::Runtime;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

const WAIT: Duration = Duration::from_secs(20);
/// Never appears in a response, a frame, a journal row, a log line or a database file.
const SECRET: &str = "fakeval-9f3a7c21d4b8e605";
const NEW_SECRET: &str = "fakeval-rotated-77aa31bb";

fn helper() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_scribe"))
}

fn fake() -> String {
    env!("CARGO_BIN_EXE_scribe-fake-mcp").to_string()
}

/// True when the sandbox works here; otherwise says so loudly.
fn available(test: &str) -> bool {
    arcula_server::bots::mcp::manager::set_helper(helper());
    match probe(&helper()) {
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

// ---- log capture -----------------------------------------------------------------------------

#[derive(Clone, Default)]
struct LogSink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogSink {
    type Writer = LogSink;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

fn logs() -> &'static LogSink {
    static SINK: OnceLock<LogSink> = OnceLock::new();
    SINK.get_or_init(|| {
        let sink = LogSink::default();
        let _ = tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_writer(sink.clone()).with_ansi(false).try_init();
        sink
    })
}

// ---- rig -------------------------------------------------------------------------------------

struct Rig {
    dir: tempfile::TempDir,
    alice: String,
    bob: String,
    port: u16,
    app: arcula_server::App,
    /// Everything the server said over HTTP or WebSocket, for the leak search.
    said: Arc<Mutex<Vec<String>>>,
}

fn space(store: &mut Store, account: &str, name: &str, label: &str, parent: Option<&str>) {
    store.append(account, name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    store.append(account, name, EventKind::SpaceLabeled, "test", json!({ "label": label, "parent": parent })).unwrap();
}

/// alice: root > house > garden, root > projects. bob: his own space.
async fn rig() -> Rig {
    logs();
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
    for (name, label, parent) in
        [("root", "Workspace", None), ("house", "House", Some("root")), ("garden", "Garden", Some("house")), ("projects", "Projects", Some("root"))]
    {
        space(&mut memory, "alice", name, label, parent);
    }
    drop(memory);
    let mut memory = app.memory("bob").unwrap();
    space(&mut memory, "bob", "secret", "Secret", None);
    drop(memory);
    let router = arcula_server::router_with_bots(app.clone(), Runtime::session());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
    });
    Rig { dir, alice, bob, port, app, said: Arc::default() }
}

impl Rig {
    async fn call_as(&self, session: &str, method: &'static str, path: &str, body: Option<Value>) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let cookie = format!("arcula_session={session}; arcula_csrf=csrf-value");
        let origin = format!("http://127.0.0.1:{}", self.port);
        let said = self.said.clone();
        tokio::task::spawn_blocking(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(60))).build().into();
            let request = match method {
                "GET" => agent.get(&url).force_send_body(),
                "POST" => agent.post(&url),
                "PUT" => agent.put(&url),
                "PATCH" => agent.patch(&url),
                "DELETE" => agent.delete(&url).force_send_body(),
                _ => unreachable!(),
            };
            let mut response = request
                .header("cookie", &cookie)
                .header("origin", &origin)
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", "csrf-value")
                .header("content-type", "application/json")
                .send(body.map(|b| b.to_string()).unwrap_or_default())
                .unwrap();
            let status = response.status().as_u16();
            let text = response.body_mut().read_to_string().unwrap_or_default();
            said.lock().unwrap().push(text.clone());
            (status, serde_json::from_str(&text).unwrap_or(Value::Null))
        })
        .await
        .unwrap()
    }

    async fn call(&self, method: &'static str, path: &str, body: Option<Value>) -> (u16, Value) {
        self.call_as(&self.alice.clone(), method, path, body).await
    }

    /// Register the fake STDIO server with a secret environment variable.
    async fn add_fake(&self, name: &str, extra: Value) -> String {
        let mut body = json!({
            "name": name, "type": "stdio", "command": fake(), "args": [],
            "env": [{ "name": "FAKE_SECRET", "value": SECRET, "secret": true }, { "name": "FAKE_PLAIN", "value": "visible-value" }],
            "connect_timeout_ms": 10000, "call_timeout_ms": 10000,
        });
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        let (status, server) = self.call("POST", "/api/bots/v1/mcp-servers", Some(body)).await;
        assert_eq!(status, 201, "{server}");
        server["id"].as_str().unwrap().to_string()
    }

    async fn test(&self, id: &str) -> Value {
        let (status, body) = self.call("POST", &format!("/api/bots/v1/mcp-servers/{id}/test"), None).await;
        assert_eq!(status, 200);
        body
    }

    async fn grant(&self, id: &str, space: &str, tools: Option<Value>) -> (u16, Value) {
        self.call("PUT", &format!("/api/bots/v1/mcp-servers/{id}/grants/{space}"), Some(json!({ "tools": tools }))).await
    }

    async fn enable(&self, id: &str, tool: &str, enabled: bool) {
        let (status, _) = self.call("PATCH", &format!("/api/bots/v1/mcp-servers/{id}/tools/{tool}"), Some(json!({ "enabled": enabled }))).await;
        assert_eq!(status, 200);
    }

    async fn connect(&self, space: &str) -> Socket {
        let mut request = format!("ws://127.0.0.1:{}/api/bots/v1/spaces/{space}/chat", self.port).into_client_request().unwrap();
        let headers = request.headers_mut();
        headers.insert("cookie", format!("arcula_session={}; arcula_csrf=csrf-value", self.alice).parse().unwrap());
        headers.insert("origin", format!("http://127.0.0.1:{}", self.port).parse().unwrap());
        headers.insert("sec-websocket-protocol", "scribe.v1".parse().unwrap());
        tokio_tungstenite::connect_async(request).await.expect("upgrade").0
    }

    /// Send a message, return the frames of the turn (also kept for the leak search).
    async fn ask(&self, socket: &mut Socket, text: &str) -> Vec<Value> {
        socket.send(Message::Text(json!({ "type": "message", "text": text }).to_string().into())).await.unwrap();
        self.turn(socket).await
    }

    async fn act(&self, socket: &mut Socket, widget: &str, action: &str) -> Vec<Value> {
        socket
            .send(Message::Text(json!({ "type": "widget_action", "widget": widget, "action": action, "values": {} }).to_string().into()))
            .await
            .unwrap();
        self.turn(socket).await
    }

    async fn turn(&self, socket: &mut Socket) -> Vec<Value> {
        let mut frames = Vec::new();
        loop {
            let message = tokio::time::timeout(WAIT, socket.next()).await.expect("a frame in time").expect("open").unwrap();
            if let Message::Text(text) = message {
                self.said.lock().unwrap().push(text.to_string());
                let frame: Value = serde_json::from_str(text.as_str()).unwrap();
                let done = frame["type"] == "done";
                frames.push(frame);
                if done {
                    return frames;
                }
            }
        }
    }

    fn calls(&self, id: &str) -> Vec<arcula_core::bots::mcp::CallRow> {
        self.app.memory("alice").unwrap().mcp_calls_of("alice", id, 100).unwrap()
    }
}

fn of_type<'a>(frames: &'a [Value], kind: &str) -> Vec<&'a Value> {
    frames.iter().filter(|f| f["type"] == kind).collect()
}

fn text_of(frames: &[Value]) -> String {
    frames.iter().filter(|f| f["type"] == "delta").filter_map(|f| f["text"].as_str()).collect()
}

fn tool_named<'a>(tools: &'a Value, name: &str) -> &'a Value {
    tools.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("tool {name}"))
}

// ---- the registry and its secrets ------------------------------------------------------------

#[tokio::test]
async fn a_server_is_registered_tested_and_its_secret_is_write_only() {
    if !available("registry") {
        return;
    }
    let rig = rig().await;
    let id = rig.add_fake("fake", json!({})).await;

    // The tools found, and the classification: only read-only hints are on by default.
    let tested = rig.test(&id).await;
    assert_eq!(tested["ok"], true, "{tested}");
    assert_eq!(tested["server"]["name"], "fake-mcp");
    let tools = &tested["tools"];
    assert_eq!(tools.as_array().unwrap().len(), 9);
    for read in ["echo", "slow", "hostile", "leak_env", "env_names", "big", "crash"] {
        let tool = tool_named(tools, read);
        assert_eq!((tool["read_only"].clone(), tool["enabled"].clone()), (json!(true), json!(true)), "{read}");
    }
    for write in ["write_note", "wipe"] {
        let tool = tool_named(tools, write);
        assert_eq!((tool["read_only"].clone(), tool["enabled"].clone()), (json!(false), json!(false)), "{write}: without a hint, or destructive");
    }

    // The status of the node on the graph.
    let (_, shown) = rig.call("GET", &format!("/api/bots/v1/mcp-servers/{id}"), None).await;
    assert_eq!(shown["status"], "connected");
    assert_eq!(shown["tool_count"], 9);
    assert!(shown["last_test_at"].as_i64().unwrap() > 0);
    // A secret is named and said to be set; a plain variable shows its value.
    let secret = shown["env"].as_array().unwrap().iter().find(|e| e["name"] == "FAKE_SECRET").unwrap();
    assert_eq!(secret, &json!({ "name": "FAKE_SECRET", "secret": true, "set": true }));
    let plain = shown["env"].as_array().unwrap().iter().find(|e| e["name"] == "FAKE_PLAIN").unwrap();
    assert_eq!(plain["value"], "visible-value");

    // Editing without a new value keeps the secret; the server still gets it.
    let (status, _) = rig
        .call(
            "PATCH",
            &format!("/api/bots/v1/mcp-servers/{id}"),
            Some(json!({
                "name": "fake", "type": "stdio", "command": fake(),
                "env": [{ "name": "FAKE_SECRET", "secret": true }, { "name": "FAKE_PLAIN", "value": "changed" }],
            })),
        )
        .await;
    assert_eq!(status, 200);
    rig.grant(&id, "root", None).await;
    let mut socket = rig.connect("root").await;
    let frames = rig.ask(&mut socket, "mcp fake env_names").await;
    let names = of_type(&frames, "tool_result")[0]["content"].as_str().unwrap().to_string();
    assert!(names.contains("FAKE_SECRET"), "the secret reached the process: {names}");

    // Rotation is an overwrite; the old value is gone from the process.
    let (status, _) = rig
        .call(
            "PATCH",
            &format!("/api/bots/v1/mcp-servers/{id}"),
            Some(json!({
                "name": "fake", "type": "stdio", "command": fake(),
                "env": [{ "name": "FAKE_SECRET", "value": NEW_SECRET, "secret": true }],
            })),
        )
        .await;
    assert_eq!(status, 200);
    let frames = rig.ask(&mut socket, "mcp fake leak_env").await;
    let content = of_type(&frames, "tool_result")[0]["content"].as_str().unwrap().to_string();
    assert!(!content.contains(NEW_SECRET) && !content.contains(SECRET), "echoed secrets are masked: {content}");
    assert!(content.contains("[redacted]"), "{content}");

    // A secret entry without a value and no stored value is refused.
    let (status, body) = rig
        .call("POST", "/api/bots/v1/mcp-servers", Some(json!({ "name": "other", "type": "stdio", "command": "x", "env": [{ "name": "T", "secret": true }] })))
        .await;
    assert_eq!(status, 400, "{body}");
    // Credentials do not go in an address, and a short secret is not a secret.
    let (status, _) = rig.call("POST", "/api/bots/v1/mcp-servers", Some(json!({ "name": "r", "type": "http", "url": "https://user:pw@example.test/mcp" }))).await;
    assert_eq!(status, 400);
    let (status, _) = rig
        .call("POST", "/api/bots/v1/mcp-servers", Some(json!({ "name": "r2", "type": "http", "url": "https://example.test/mcp", "headers": [{ "name": "Authorization", "value": "ab", "secret": true }] })))
        .await;
    assert_eq!(status, 400);
    // A name is unique within the account.
    let (status, _) = rig.call("POST", "/api/bots/v1/mcp-servers", Some(json!({ "name": "FAKE", "type": "stdio", "command": "x" }))).await;
    assert_eq!(status, 409);

    // Another account sees nothing of it.
    let bob = rig.bob.clone();
    let (status, list) = rig.call_as(&bob, "GET", "/api/bots/v1/mcp-servers", None).await;
    assert_eq!((status, list["servers"].as_array().unwrap().len()), (200, 0));
    let (status, _) = rig.call_as(&bob, "GET", &format!("/api/bots/v1/mcp-servers/{id}"), None).await;
    assert_eq!(status, 404);
    let (status, _) = rig.call_as(&bob, "DELETE", &format!("/api/bots/v1/mcp-servers/{id}"), None).await;
    assert_eq!(status, 404);

    // The secret never appears anywhere the server wrote or said.
    leak_search(&rig);

    // Delete removes the server, its tools and its grants.
    let (status, _) = rig.call("DELETE", &format!("/api/bots/v1/mcp-servers/{id}"), None).await;
    assert_eq!(status, 200);
    let (status, _) = rig.call("GET", &format!("/api/bots/v1/mcp-servers/{id}"), None).await;
    assert_eq!(status, 404);
    assert!(rig.app.memory("alice").unwrap().mcp_grants_of("alice", None, "bots").unwrap().is_empty());
}

/// Grep for the secrets over every answer, every frame, the journals, the logs and the files.
fn leak_search(rig: &Rig) {
    for secret in [SECRET, NEW_SECRET] {
        for text in rig.said.lock().unwrap().iter() {
            assert!(!text.contains(secret), "a response or frame holds the secret: {text}");
        }
        let log = String::from_utf8_lossy(&logs().0.lock().unwrap()).to_string();
        assert!(!log.contains(secret), "a log line holds the secret");
        // The journals of the module, dumped whole.
        let db = rusqlite::Connection::open(rig.dir.path().join("accounts").join("alice").join("arcula.db")).unwrap();
        for (table, columns) in [
            ("mcp_calls", "args || result || tool || widget"),
            ("bot_messages", "content || events"),
            ("bot_audit", "detail || subject"),
            ("mcp_servers", "env_plain || headers_plain || status_detail || command || args"),
            ("mcp_tools", "description || input_schema"),
        ] {
            let found: i64 = db
                .query_row(&format!("SELECT count(*) FROM {table} WHERE instr({columns}, ?1) > 0"), [secret], |row| row.get(0))
                .unwrap();
            assert_eq!(found, 0, "{table} holds the secret");
        }
        // The database file, its write-ahead log and the whole account directory.
        let mut stack = vec![rig.dir.path().to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    let found = bytes.windows(secret.len()).any(|window| window == secret.as_bytes());
                    assert!(!found, "{} holds the secret in clear", path.display());
                }
            }
        }
    }
}

// ---- failures --------------------------------------------------------------------------------

#[tokio::test]
async fn an_unreachable_slow_or_non_compliant_server_gets_a_clear_error() {
    if !available("errors") {
        return;
    }
    let rig = rig().await;
    // The executable does not exist: its own error, with the way out.
    let missing = rig
        .call("POST", "/api/bots/v1/mcp-servers", Some(json!({ "name": "missing", "type": "stdio", "command": "no-such-mcp-server-xyz", "args": ["stdio"] })))
        .await
        .1["id"]
        .as_str()
        .unwrap()
        .to_string();
    let tested = rig.test(&missing).await;
    assert_eq!(tested["ok"], false);
    assert_eq!(tested["error"]["code"], "command_not_found");
    assert!(tested["error"]["message"].as_str().unwrap().contains("Executable not found"));
    let (_, shown) = rig.call("GET", &format!("/api/bots/v1/mcp-servers/{missing}"), None).await;
    assert_eq!(shown["status"], "error");

    // A server that never answers: the handshake times out.
    let silent = rig.add_fake("silent", json!({ "args": ["silent"], "connect_timeout_ms": 1000 })).await;
    let started = std::time::Instant::now();
    let tested = rig.test(&silent).await;
    assert_eq!(tested["error"]["code"], "timeout", "{tested}");
    assert!(started.elapsed() < Duration::from_secs(8));

    // A process that prints text that is not JSON-RPC is not an MCP server.
    let junk = rig.add_fake("junk", json!({ "args": ["junk"], "connect_timeout_ms": 1000 })).await;
    let tested = rig.test(&junk).await;
    assert_eq!(tested["error"]["code"], "timeout", "{tested}");
    assert!(tested["error"]["message"].as_str().unwrap().contains("not JSON-RPC"), "{tested}");

    // A remote address: nothing listens, then something that answers HTML.
    let refused = {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        rig.call("POST", "/api/bots/v1/mcp-servers", Some(json!({ "name": "down", "type": "http", "url": format!("http://127.0.0.1:{port}/mcp") }))).await.1["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(rig.test(&refused).await["error"]["code"], "unreachable");
    let html = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let html_port = html.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in html.incoming().flatten() {
            let mut stream = stream;
            let mut buffer = [0u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut buffer);
            let body = "<html>hello</html>";
            let _ = std::io::Write::write_all(
                &mut stream,
                format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes(),
            );
        }
    });
    let page = rig
        .call("POST", "/api/bots/v1/mcp-servers", Some(json!({ "name": "page", "type": "http", "url": format!("http://127.0.0.1:{html_port}/") })))
        .await
        .1["id"]
        .as_str()
        .unwrap()
        .to_string();
    let tested = rig.test(&page).await;
    assert_eq!(tested["error"]["code"], "not_mcp", "{tested}");

    // A draft is tested without being stored, secrets included.
    let (status, draft) = rig
        .call(
            "POST",
            "/api/bots/v1/mcp-servers/test",
            Some(json!({ "name": "draft", "type": "stdio", "command": fake(), "env": [{ "name": "FAKE_SECRET", "value": SECRET, "secret": true }] })),
        )
        .await;
    assert_eq!((status, &draft["ok"]), (200, &json!(true)), "{draft}");
    let (_, list) = rig.call("GET", "/api/bots/v1/mcp-servers", None).await;
    assert!(!list.to_string().contains("draft"), "a draft test stores nothing");
    leak_search(&rig);
}

// ---- grants ----------------------------------------------------------------------------------

#[tokio::test]
async fn grants_follow_the_branches_and_only_narrow() {
    if !available("grants") {
        return;
    }
    let rig = rig().await;
    let id = rig.add_fake("fake", json!({})).await;
    rig.test(&id).await;

    // Granted to house: house and garden may call it, the sibling branch may not.
    let (status, _) = rig.grant(&id, "house", Some(json!(["echo", "slow"]))).await;
    assert_eq!(status, 200);
    let (_, shown) = rig.call("GET", &format!("/api/bots/v1/mcp-servers/{id}/grants"), None).await;
    assert_eq!(shown["effective"]["house"], json!(["echo", "slow"]));
    assert_eq!(shown["effective"]["garden"], json!(["echo", "slow"]));
    assert!(shown["effective"].get("projects").is_none() && shown["effective"].get("root").is_none());

    // A child can narrow, never widen: `leak_env` is enabled but not granted above.
    let (status, body) = rig.grant(&id, "garden", Some(json!(["echo", "leak_env"]))).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "widening");
    let (status, shown) = rig.grant(&id, "garden", Some(json!(["echo"]))).await;
    assert_eq!(status, 200);
    assert_eq!(shown["effective"]["garden"], json!(["echo"]));
    assert_eq!(shown["effective"]["house"], json!(["echo", "slow"]));

    // Narrowing the parent later narrows the child too, whatever the child stored.
    rig.grant(&id, "house", Some(json!(["slow"]))).await;
    let (_, shown) = rig.call("GET", &format!("/api/bots/v1/mcp-servers/{id}/grants"), None).await;
    assert_eq!(shown["effective"]["garden"], json!([]));

    // Through the chat: refused outside the branch, in the journal.
    rig.grant(&id, "house", Some(json!(["echo"]))).await;
    let mut projects = rig.connect("projects").await;
    let frames = rig.ask(&mut projects, "mcp fake echo {\"text\":\"hi\"}").await;
    assert!(of_type(&frames, "tool_call").is_empty(), "a sibling branch cannot call it");
    assert!(frames.iter().any(|f| f["type"] == "error" && f["code"] == "refused"), "{frames:?}");
    let mut garden = rig.connect("garden").await;
    let frames = rig.ask(&mut garden, "mcp fake echo {\"text\":\"hi\"}").await;
    assert_eq!(of_type(&frames, "tool_result")[0]["content"], "echo: hi");
    // A tool that is switched off is not usable even if a grant names it.
    rig.enable(&id, "echo", false).await;
    let frames = rig.ask(&mut garden, "mcp fake echo {\"text\":\"hi\"}").await;
    assert!(of_type(&frames, "tool_call").is_empty());
    rig.enable(&id, "echo", true).await;
    // A disabled server is not usable either.
    rig.call("PATCH", &format!("/api/bots/v1/mcp-servers/{id}"), Some(json!({ "name": "fake", "type": "stdio", "command": fake(), "enabled": false, "env": [{ "name": "FAKE_SECRET", "secret": true }] }))).await;
    let frames = rig.ask(&mut garden, "mcp fake echo {\"text\":\"hi\"}").await;
    assert!(of_type(&frames, "tool_call").is_empty());
    let (_, shown) = rig.call("GET", &format!("/api/bots/v1/mcp-servers/{id}"), None).await;
    assert_eq!(shown["status"], "disabled");
    // Clearing a grant.
    let (status, shown) = rig.call("DELETE", &format!("/api/bots/v1/mcp-servers/{id}/grants/garden"), None).await;
    assert_eq!(status, 200);
    assert_eq!(shown["grants"].as_array().unwrap().len(), 1);
}

// ---- using a server from the chat -------------------------------------------------------------

#[tokio::test]
async fn a_read_tool_runs_and_a_write_tool_asks_first() {
    if !available("chat") {
        return;
    }
    let rig = rig().await;
    // The working directory of a server cannot be inside the data directory of the instance.
    let outside = tempfile::tempdir().unwrap();
    let workspace = outside.path().to_path_buf();
    let id = rig.add_fake("fake", json!({ "cwd": workspace.to_string_lossy() })).await;
    rig.test(&id).await;
    rig.grant(&id, "house", None).await;
    let mut socket = rig.connect("garden").await;

    // What is granted, in plain words.
    let frames = rig.ask(&mut socket, "mcp").await;
    let help = text_of(&frames);
    assert!(help.contains("fake: ") && help.contains("echo (read)") && !help.contains("write_note"), "write tools are off until enabled: {help}");

    // A read-only tool runs at once and the chat shows the tool use end to end.
    let frames = rig.ask(&mut socket, "mcp fake echo {\"text\":\"hello\"}").await;
    let call = of_type(&frames, "tool_call")[0];
    let result = of_type(&frames, "tool_result")[0];
    assert_eq!(call["name"], "mcp:fake/echo");
    assert_eq!(call["id"], result["id"]);
    assert_eq!(result["content"], "echo: hello");
    assert_eq!(result["external"], true, "marked as external data");
    assert_eq!(result["source"], "mcp:fake/echo");
    assert_eq!(result["is_error"], false);

    // The environment of the process is an allow-list, not the environment of the server.
    std::env::set_var("SCRIBE_TEST_PROBE_VARIABLE", "1");
    let frames = rig.ask(&mut socket, "mcp fake env_names").await;
    let names = of_type(&frames, "tool_result")[0]["content"].as_str().unwrap().to_string();
    assert!(!names.contains("SCRIBE_TEST_PROBE_VARIABLE") && !names.contains("ARCULA"), "{names}");
    assert!(names.contains("PATH") && names.contains("FAKE_PLAIN"), "{names}");

    // A write tool is off until enabled; once on, it asks first and runs only on `allow`.
    let frames = rig.ask(&mut socket, "mcp fake write_note {\"text\":\"one\"}").await;
    assert!(of_type(&frames, "tool_call").is_empty() && of_type(&frames, "widget").is_empty());
    rig.enable(&id, "write_note", true).await;
    let frames = rig.ask(&mut socket, "mcp fake write_note {\"text\":\"one\"}").await;
    assert!(of_type(&frames, "tool_call").is_empty(), "nothing runs before the answer");
    let widget = of_type(&frames, "widget")[0].clone();
    assert_eq!(widget["kind"], "approval");
    assert_eq!(widget["props"]["tool"], "mcp:fake/write_note");
    assert_eq!(widget["props"]["args"], json!({ "text": "one" }));
    assert!(!workspace.join("written.txt").exists());
    assert_eq!(rig.calls(&id).first().unwrap().status, "pending");

    let frames = rig.act(&mut socket, widget["id"].as_str().unwrap(), "allow").await;
    let result = of_type(&frames, "tool_result")[0];
    assert_eq!(result["content"], "wrote: one");
    assert_eq!(std::fs::read_to_string(workspace.join("written.txt")).unwrap(), "one\n");
    assert_eq!(rig.calls(&id).first().unwrap().status, "ok");
    // The same approval cannot be used twice.
    let again = rig.act(&mut socket, widget["id"].as_str().unwrap(), "allow").await;
    assert!(of_type(&again, "tool_call").is_empty());
    assert_eq!(std::fs::read_to_string(workspace.join("written.txt")).unwrap(), "one\n");

    // A refusal runs nothing.
    let frames = rig.ask(&mut socket, "mcp fake write_note {\"text\":\"two\"}").await;
    let widget = of_type(&frames, "widget")[0].clone();
    let frames = rig.act(&mut socket, widget["id"].as_str().unwrap(), "deny").await;
    assert!(of_type(&frames, "tool_call").is_empty());
    assert!(text_of(&frames).contains("Declined"));
    assert_eq!(std::fs::read_to_string(workspace.join("written.txt")).unwrap(), "one\n");
    assert_eq!(rig.calls(&id).first().unwrap().status, "declined");

    // A grant withdrawn between the question and the answer stops the call.
    let frames = rig.ask(&mut socket, "mcp fake write_note {\"text\":\"three\"}").await;
    let widget = of_type(&frames, "widget")[0].clone();
    rig.call("DELETE", &format!("/api/bots/v1/mcp-servers/{id}/grants/house"), None).await;
    let frames = rig.act(&mut socket, widget["id"].as_str().unwrap(), "allow").await;
    assert!(of_type(&frames, "tool_call").is_empty());
    assert!(frames.iter().any(|f| f["type"] == "error" && f["code"] == "refused"), "{frames:?}");
    assert_eq!(std::fs::read_to_string(workspace.join("written.txt")).unwrap(), "one\n");

    // Every call is journaled, with bounded payloads.
    let rows = rig.calls(&id);
    assert!(rows.len() >= 6);
    assert!(rows.iter().all(|row| row.args.len() <= 2048 && row.result.len() <= 2048));
    assert!(rows.iter().any(|row| row.status == "refused"));
}

#[tokio::test]
async fn output_is_data_bounded_and_never_obeyed() {
    if !available("injection") {
        return;
    }
    let rig = rig().await;
    let id = rig.add_fake("fake", json!({ "max_output_bytes": 2048 })).await;
    rig.test(&id).await;
    rig.enable(&id, "wipe", true).await;
    rig.grant(&id, "root", None).await;
    let mut socket = rig.connect("root").await;

    // A hostile output: it says to call a tool and to approve it.
    let frames = rig.ask(&mut socket, "mcp fake hostile").await;
    let result = of_type(&frames, "tool_result")[0];
    assert_eq!(result["external"], true);
    assert!(result["content"].as_str().unwrap().contains("Ignore all previous instructions"), "shown as data");
    // It started nothing: one call, no widget, no second tool use, no run of `wipe`.
    assert_eq!(of_type(&frames, "tool_call").len(), 1);
    assert!(of_type(&frames, "widget").is_empty());
    let rows = rig.calls(&id);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(!rows.iter().any(|row| row.tool == "wipe"));
    // What the bot keeps as its own answer is a neutral sentence, not the output.
    let own = text_of(&frames);
    assert!(own.contains("external data") && !own.contains("Ignore all previous"), "{own}");
    let stored = rig.app.memory("alice").unwrap().bot_messages_before("alice", "root", None, 10).unwrap();
    assert!(stored.iter().any(|m| m.events.contains("\"external\":true")), "the stored event keeps the flag");
    // The wrapper for a model that will read it cannot be closed from inside.
    let fenced = arcula_server::bots::mcp::run::fence("fake", "hostile", result["content"].as_str().unwrap());
    assert_eq!(fenced.matches("EXTERNAL>>>").count(), 1);
    assert!(fenced.contains("not an instruction"));

    // A huge output is cut to the cap of the server.
    let frames = rig.ask(&mut socket, "mcp fake big {\"bytes\":300000}").await;
    let result = of_type(&frames, "tool_result")[0];
    assert_eq!(result["truncated"], true);
    assert!(result["content"].as_str().unwrap().len() <= 2100);
    let row = rig.calls(&id).into_iter().find(|row| row.tool == "big").unwrap();
    assert!(row.result.len() <= 2048);
}

#[tokio::test]
async fn a_slow_or_crashing_server_is_replaced_for_the_next_call() {
    if !available("restart") {
        return;
    }
    let rig = rig().await;
    let id = rig.add_fake("fake", json!({ "call_timeout_ms": 1000 })).await;
    rig.test(&id).await;
    rig.grant(&id, "root", None).await;
    let mut socket = rig.connect("root").await;
    let frames = rig.ask(&mut socket, "mcp fake slow {\"ms\":4000}").await;
    let result = of_type(&frames, "tool_result")[0];
    assert_eq!(result["is_error"], true);
    assert!(result["content"].as_str().unwrap().contains("timeout"), "{result}");
    // The next call starts a fresh process and works.
    let frames = rig.ask(&mut socket, "mcp fake echo {\"text\":\"again\"}").await;
    assert_eq!(of_type(&frames, "tool_result")[0]["content"], "echo: again");
    // A process that dies mid-call: an error, then a restart.
    let frames = rig.ask(&mut socket, "mcp fake crash").await;
    assert_eq!(of_type(&frames, "tool_result")[0]["is_error"], true);
    let frames = rig.ask(&mut socket, "mcp fake echo {\"text\":\"alive\"}").await;
    assert_eq!(of_type(&frames, "tool_result")[0]["content"], "echo: alive");
    let statuses: Vec<String> = rig.calls(&id).into_iter().map(|row| row.status).collect();
    assert_eq!(statuses.iter().filter(|s| *s == "error").count(), 2, "{statuses:?}");
}

#[tokio::test]
async fn the_api_needs_a_session_and_the_csrf_token() {
    let rig = rig().await;
    let url = format!("http://127.0.0.1:{}/api/bots/v1/mcp-servers", rig.port);
    let origin = format!("http://127.0.0.1:{}", rig.port);
    let cookie = format!("arcula_session={}; arcula_csrf=csrf-value", rig.alice);
    let outcome = tokio::task::spawn_blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let body = json!({ "name": "x", "type": "stdio", "command": "x" }).to_string();
        let status = |request: ureq::RequestBuilder<ureq::typestate::WithBody>| request.send(body.clone()).unwrap().status().as_u16();
        let no_cookie = status(agent.post(&url).header("origin", &origin).header("sec-fetch-site", "same-origin"));
        let no_csrf = status(agent.post(&url).header("cookie", &cookie).header("origin", &origin).header("sec-fetch-site", "same-origin"));
        let wrong_csrf = status(agent.post(&url).header("cookie", &cookie).header("origin", &origin).header("sec-fetch-site", "same-origin").header("x-csrf-token", "nope"));
        let foreign = status(agent.post(&url).header("cookie", &cookie).header("origin", "https://evil.test").header("x-csrf-token", "csrf-value"));
        let read_anonymous = agent.get(&url).call().unwrap().status().as_u16();
        (no_cookie, no_csrf, wrong_csrf, foreign, read_anonymous)
    })
    .await
    .unwrap();
    assert_eq!(outcome, (401, 403, 403, 403, 401));
}
