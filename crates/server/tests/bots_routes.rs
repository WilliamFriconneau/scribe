// SPDX-License-Identifier: AGPL-3.0-only
//! Bots workspace: home page and files, authentication refusals and the read-only API,
//! on a throwaway instance with invented data.
#![cfg(feature = "bots")]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use arcula_core::{EventKind, Store};
use arcula_server::bots::Runtime;
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{HeaderMap, Method, Request};
use http_body_util::BodyExt;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tower::ServiceExt;

const TOKEN: &str = "test-token-0123456789-abcdefghij";
const HOST: &str = "scribe.test";

struct Rig {
    dir: tempfile::TempDir,
    app: arcula_server::App,
    alice: String,
    bob: String,
}

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not json: {}", self.body))
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

fn account_db(dir: &Path, account: &str) -> PathBuf {
    dir.join("accounts").join(account).join("arcula.db")
}

fn space(store: &mut Store, account: &str, name: &str, label: Option<&str>, parent: Option<&str>) {
    store.append(account, name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    if label.is_some() || parent.is_some() {
        store
            .append(account, name, EventKind::SpaceLabeled, "test", json!({ "label": label, "parent": parent }))
            .unwrap();
    }
}

fn bot(conn: &Connection, account: &str, space: &str, instructions: &str, inherits: bool) {
    conn.execute(
        "INSERT INTO bots (account, space, instructions, inherits, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 10, 10)",
        params![account, space, instructions, inherits as i64],
    )
    .unwrap();
}

fn message(conn: &Connection, account: &str, space: &str, role: &str, content: &str, events: &str, at: i64) {
    conn.execute(
        "INSERT INTO bot_messages (account, space, role, content, events, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![account, space, role, content, events, at],
    )
    .unwrap();
}

/// Two accounts. alice: root > house > garden, root > projects (retired), a note-only space "notes".
/// bob: one space "secret" with a bot and a message.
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
    space(&mut memory, "alice", "root", Some("Workspace"), None);
    space(&mut memory, "alice", "house", Some("House"), Some("root"));
    space(&mut memory, "alice", "garden", Some("Garden"), Some("house"));
    space(&mut memory, "alice", "projects", Some("Projects"), Some("root"));
    memory.append("alice", "projects", EventKind::SpaceRetired, "test", json!({})).unwrap();
    memory
        .append("alice", "notes", EventKind::NoteCreated, "test", json!({ "title": "t", "body": "b" }))
        .unwrap();
    drop(memory);
    let mut memory = app.memory("bob").unwrap();
    space(&mut memory, "bob", "secret", Some("Secret"), None);
    drop(memory);

    let conn = Connection::open(account_db(dir.path(), "alice")).unwrap();
    bot(&conn, "alice", "root", "Be concise.", true);
    bot(&conn, "alice", "house", "Stay in the house.", true);
    bot(&conn, "alice", "garden", "Water the plants.", true);
    conn.execute(
        "INSERT INTO bot_settings (account, space, provider, model, effort, context_tokens, updated_at)
         VALUES ('alice', 'garden', 'demo', 'demo-1', 'medium', 8000, 11)",
        [],
    )
    .unwrap();
    for n in 1..=5 {
        message(&conn, "alice", "garden", if n % 2 == 1 { "user" } else { "assistant" }, &format!("message {n}"), "[]", 100 + n);
    }
    message(
        &conn,
        "alice",
        "garden",
        "assistant",
        "with events",
        r#"[{"type":"delta","text":"with events"},{"type":"widget","id":"w-1","kind":"note","props":{}}]"#,
        200,
    );
    let conn = Connection::open(account_db(dir.path(), "bob")).unwrap();
    bot(&conn, "bob", "secret", "Bob only.", true);
    message(&conn, "bob", "secret", "user", "bob private message", "[]", 5);
    Rig { dir, app, alice, bob }
}

fn router(rig: &Rig, runtime: Runtime, peer: [u8; 4]) -> axum::Router {
    arcula_server::router_with_bots(rig.app.clone(), runtime)
        .layer(axum::Extension(ConnectInfo(SocketAddr::from((peer, 4242)))))
}

fn session_router(rig: &Rig) -> axum::Router {
    router(rig, Runtime::session(), [127, 0, 0, 1])
}

fn cookie(session: &str) -> String {
    format!("arcula_session={session}; arcula_csrf=csrf-value")
}

async fn send(app: &axum::Router, method: &str, path: &str, headers: &[(&str, &str)]) -> Reply {
    let mut request = Request::builder().method(Method::from_bytes(method.as_bytes()).unwrap()).uri(path);
    let mut has_host = false;
    for (name, value) in headers {
        has_host |= name.eq_ignore_ascii_case("host");
        request = request.header(*name, *value);
    }
    if !has_host {
        request = request.header("host", HOST);
    }
    let response = app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply { status, headers, body: String::from_utf8_lossy(&bytes).to_string() }
}

async fn get_as(app: &axum::Router, session: &str, path: &str) -> Reply {
    let cookie = cookie(session);
    send(app, "GET", path, &[("cookie", cookie.as_str())]).await
}

// ---- home page and files ---------------------------------------------------------------

#[tokio::test]
async fn the_workspace_is_the_home_page_for_a_signed_in_person() {
    let rig = rig();
    let app = session_router(&rig);
    let reply = get_as(&app, &rig.alice, "/").await;
    assert_eq!(reply.status, 200);
    assert!(reply.body.contains(r#"<div id="app">"#), "{}", reply.body);
    assert!(reply.header("content-type").unwrap().starts_with("text/html"));
    let csp = reply.header("content-security-policy").unwrap();
    let scripts = csp.split(';').map(str::trim).find(|part| part.starts_with("script-src")).unwrap();
    assert_eq!(scripts, "script-src 'self'", "{csp}");
    assert!(csp.contains("manifest-src 'self'") && csp.contains("worker-src 'self'"));
}

#[tokio::test]
async fn the_home_page_asks_a_visitor_to_sign_in_and_come_back() {
    let rig = rig();
    let app = session_router(&rig);
    let reply = send(&app, "GET", "/", &[]).await;
    assert_eq!(reply.status, 303);
    assert_eq!(reply.header("location"), Some("/mem?next=%2F"));
    let reply = send(&app, "GET", "/?next=%2Fapp%2Fbases", &[]).await;
    assert_eq!(reply.header("location"), Some("/mem?next=%2Fapp%2Fbases"));
    // Parameters added on the way back (a proxy adds its own) must not lose the way home.
    for asked in ["/?code=abc&state=xyz", "/?next=%2F%2Fexemple.test", "/?next=https%3A%2F%2Fexemple.test", "/?next=%2F%5Cx", "/?next=%2Fa%0Db"] {
        let reply = send(&app, "GET", asked, &[]).await;
        assert_eq!(reply.header("location"), Some("/mem?next=%2F"), "{asked}");
    }
    let reply = send(&app, "GET", "/", &[("cookie", "arcula_session=forged")]).await;
    assert_eq!(reply.status, 303);
    assert!(!reply.body.contains(r#"<div id="app">"#));
}

#[tokio::test]
async fn the_new_frame_is_the_home_page_and_the_previous_interface_stays_at_legacy() {
    let rig = rig();
    let app = session_router(&rig);
    let home = get_as(&app, &rig.alice, "/").await;
    assert_eq!(home.status, 200);
    let version = home.body.split("/ui/v/").nth(1).and_then(|rest| rest.split('/').next()).unwrap_or_default();
    assert!(!version.is_empty() && home.body.contains(&format!("/ui/v/{version}/js/main.js")), "{}", home.body);
    assert!(!home.body.contains("\"/ui/js/"), "an unversioned file would be downloaded at every visit");
    assert!(!home.body.contains("js/app.js"));
    let legacy = get_as(&app, &rig.alice, "/legacy").await;
    assert_eq!(legacy.status, 200);
    assert!(legacy.body.contains(r#"src="js/app.js""#), "{}", legacy.body);
    // Both keep the sign-in rule: a visitor without a session is sent to sign in.
    for path in ["/", "/legacy"] {
        let anonymous = send(&app, "GET", path, &[]).await;
        assert_eq!(anonymous.status, 303, "{path}");
    }
    // The frame's files and its font are served without a credential, like the other shell files.
    for path in ["/ui/boot.js", "/ui/js/main.js", "/ui/js/frame/app.js", "/ui/css/tokens.css", "/ui/locales/fr.js"] {
        let reply = send(&app, "GET", path, &[]).await;
        assert_eq!(reply.status, 200, "{path}");
        assert!(reply.header("content-security-policy").unwrap().contains("script-src 'self'"), "{path}");
    }
}

#[tokio::test]
async fn interface_files_are_kept_by_the_browser_and_named_up_front() {
    let rig = rig();
    let app = session_router(&rig);
    let home = get_as(&app, &rig.alice, "/").await;
    assert_eq!(home.header("cache-control"), Some("no-store"));
    let linked: Vec<&str> = home.body.split('"').filter(|part| part.starts_with("/ui/v/")).collect();
    // Every module of the start graph is named, a deep one included.
    for end in ["/js/frame/app.js", "/js/core/dom.js", "/js/modules/chat/socket.js", "/locales/fr.js"] {
        assert!(linked.iter().any(|path| path.ends_with(end)), "{end} is not preloaded");
    }
    for path in &linked {
        let reply = send(&app, "GET", path, &[]).await;
        assert_eq!(reply.status, 200, "{path}");
        assert_eq!(reply.header("cache-control"), Some("public, max-age=31536000, immutable"), "{path}");
        assert!(reply.header("set-cookie").is_none(), "{path}: a kept file carries no cookie");
        assert!(reply.header("content-security-policy").unwrap().contains("script-src 'self'"), "{path}");
    }
    // A page opened before an update still gets its files, but keeps none of them.
    let old = send(&app, "GET", "/ui/v/0000000000000000/js/main.js", &[]).await;
    assert_eq!(old.status, 200);
    assert_eq!(old.header("cache-control"), Some("no-store"));
    let version = linked[0].split('/').nth(3).unwrap();
    assert_eq!(send(&app, "GET", &format!("/ui/v/{version}/js/none.js"), &[]).await.status, 404);
}

#[tokio::test]
async fn every_front_end_file_is_served_and_the_mock_is_not() {
    let rig = rig();
    let app = session_router(&rig);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/bots");
    let mut on_disk = Vec::new();
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, base, out);
            } else {
                out.push(path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    walk(&root, &root, &mut on_disk);
    on_disk.retain(|name| !name.starts_with("dev/") && name != "vendor/xterm/VERSIONS.md");
    on_disk.sort();
    let mut embedded: Vec<String> = arcula_server::bots::asset_paths().iter().map(|s| s.to_string()).collect();
    embedded.sort();
    // The shared colour tokens come from the shell directory, shared with the memory pages.
    embedded.retain(|name| name != "shell.css");
    assert_eq!(embedded, on_disk, "a front-end file is not embedded (or an embedded one is gone)");

    for path in &embedded {
        // Files hold no data: no credential needed, same for everyone.
        let reply = send(&app, "GET", &format!("/{path}"), &[]).await;
        assert_eq!(reply.status, 200, "{path}");
        let kind = reply.header("content-type").unwrap();
        match path.rsplit('.').next().unwrap() {
            "js" => assert!(kind.starts_with("text/javascript"), "{path}: {kind}"),
            "css" => assert!(kind.starts_with("text/css"), "{path}"),
            "webmanifest" => assert_eq!(kind, "application/manifest+json"),
            "png" => assert_eq!(kind, "image/png"),
            _ => {}
        }
        assert!(reply.header("content-security-policy").unwrap().contains("script-src 'self'"));
    }
    for path in ["/dev/index.html", "/dev/mock-api.js", "/dev/fixtures.js"] {
        assert_eq!(send(&app, "GET", path, &[]).await.status, 404, "{path}");
    }
}

#[tokio::test]
async fn the_front_end_asks_for_the_documented_api_base() {
    let source = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/bots/js/api.js")).unwrap();
    assert!(source.contains("\"api/bots/v1/\""), "api.js base");
    assert_eq!(arcula_server::bots::API_BASE, "/api/bots/v1");
}

#[tokio::test]
async fn the_workspace_does_not_exist_when_the_module_is_off() {
    let rig = rig();
    let app = router(&rig, Runtime::disabled(), [127, 0, 0, 1]);
    let reply = send(&app, "GET", "/", &[]).await;
    assert_eq!((reply.status, reply.header("location")), (307, Some("/mem")));
    for path in ["/api/bots/v1/tree", "/sw.js", "/js/app.js"] {
        assert_eq!(get_as(&app, &rig.alice, path).await.status, 404, "{path}");
    }
}

// ---- refusals --------------------------------------------------------------------------

const API_ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/bots/v1/session"),
    ("GET", "/api/bots/v1/tree"),
    ("GET", "/api/bots/v1/spaces/garden/messages"),
    ("GET", "/api/bots/v1/spaces/garden/config"),
    ("POST", "/api/bots/v1/spaces/garden/terminal"),
    ("GET", "/api/bots/v1/spaces/garden/chat"),
    ("GET", "/api/bots/v1/spaces/garden/tickets"),
    ("DELETE", "/api/bots/v1/spaces/garden"),
    ("GET", "/api/bots/v1/nothing/here"),
];

#[tokio::test]
async fn an_unauthenticated_request_is_refused_on_every_route() {
    let rig = rig();
    let app = session_router(&rig);
    for (method, path) in API_ROUTES {
        // From a page of this site, so that only the missing credential is at fault.
        let page = ("origin", "https://scribe.test");
        for headers in [
            vec![page],
            vec![page, ("cookie", "arcula_session=forged; arcula_csrf=x")],
            vec![page, ("authorization", "Bearer something")],
            vec![page, ("upgrade", "websocket"), ("connection", "Upgrade")],
        ] {
            let reply = send(&app, method, path, &headers).await;
            assert_eq!(reply.status, 401, "{method} {path} {headers:?}: {}", reply.body);
            let body = reply.json();
            assert_eq!(body["error"]["code"], "unauthenticated");
            assert_eq!(body["auth"]["mode"], "session");
            assert_eq!(body["auth"]["login_url"], "/mem?next=%2F");
            assert!(!reply.body.contains("message 1"));
        }
    }
}

#[tokio::test]
async fn an_anonymous_request_that_cannot_say_where_it_comes_from_is_refused_too() {
    let rig = rig();
    let app = session_router(&rig);
    for (method, path) in API_ROUTES {
        let reply = send(&app, method, path, &[]).await;
        assert!(matches!(reply.status, 401 | 403), "{method} {path}: {}", reply.status);
        assert!(!reply.body.contains("Garden"));
    }
    let reply = send(&app, "GET", "/api/bots/v1/tree", &[]).await;
    assert_eq!(reply.status, 401);
}

#[tokio::test]
async fn a_request_from_another_origin_is_refused_even_with_a_valid_session() {
    let rig = rig();
    let app = session_router(&rig);
    let cookie = cookie(&rig.alice);
    let cross: &[&[(&str, &str)]] = &[
        &[("origin", "https://evil.test")],
        &[("origin", "null")],
        &[("origin", "https://scribe.test.evil.test")],
        &[("sec-fetch-site", "cross-site")],
        &[("sec-fetch-site", "same-site")],
    ];
    for extra in cross {
        for (method, path) in [("GET", "/api/bots/v1/tree"), ("GET", "/api/bots/v1/spaces/garden/messages")] {
            let mut headers = vec![("cookie", cookie.as_str())];
            headers.extend_from_slice(extra);
            let reply = send(&app, method, path, &headers).await;
            assert_eq!(reply.status, 403, "{method} {path} {extra:?}");
            assert_eq!(reply.json()["error"]["code"], "forbidden_origin");
            assert!(!reply.body.contains("Garden"));
        }
    }
    // A WebSocket upgrade: no Origin, or another one.
    let upgrade = [("cookie", cookie.as_str()), ("upgrade", "websocket"), ("connection", "Upgrade")];
    let reply = send(&app, "GET", "/api/bots/v1/spaces/garden/chat", &upgrade).await;
    assert_eq!((reply.status, reply.json()["error"]["code"].clone()), (403, json!("forbidden_origin")));
    let mut foreign = upgrade.to_vec();
    foreign.push(("origin", "https://evil.test"));
    let reply = send(&app, "GET", "/api/bots/v1/spaces/garden/chat", &foreign).await;
    assert_eq!(reply.status, 403);
    // The same upgrade from the page itself passes the guard. These requests go through
    // `oneshot`, which cannot be upgraded, so the chat handler answers 426; the real
    // upgrade is covered end to end in `bots_chat.rs`.
    let mut own = upgrade.to_vec();
    own.push(("origin", "https://scribe.test"));
    let reply = send(&app, "GET", "/api/bots/v1/spaces/garden/chat", &own).await;
    assert_eq!(reply.status, 426);
    assert_eq!(reply.json()["error"]["code"], "upgrade_required");
}

#[tokio::test]
async fn an_unsafe_method_needs_the_csrf_token_and_a_same_origin_page() {
    let rig = rig();
    let app = session_router(&rig);
    let cookie = cookie(&rig.alice);
    let path = "/api/bots/v1/spaces/garden/terminal";
    let same = ("origin", "https://scribe.test");
    let reply = send(&app, "POST", path, &[("cookie", cookie.as_str()), same]).await;
    assert_eq!((reply.status, reply.json()["error"]["code"].clone()), (403, json!("csrf")));
    let wrong = [("cookie", cookie.as_str()), same, ("x-csrf-token", "other")];
    assert_eq!(send(&app, "POST", path, &wrong).await.status, 403);
    // Right token but no sign that a page of this site sent it.
    let bare = [("cookie", cookie.as_str()), ("x-csrf-token", "csrf-value")];
    let reply = send(&app, "POST", path, &bare).await;
    assert_eq!((reply.status, reply.json()["error"]["code"].clone()), (403, json!("forbidden_origin")));
    let foreign = [("cookie", cookie.as_str()), ("origin", "https://evil.test"), ("x-csrf-token", "csrf-value")];
    assert_eq!(send(&app, "POST", path, &foreign).await.status, 403);
    let ok = [("cookie", cookie.as_str()), same, ("x-csrf-token", "csrf-value")];
    let reply = send(&app, "POST", path, &ok).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["available"], false);
    let fetch = [("cookie", cookie.as_str()), ("sec-fetch-site", "same-origin"), ("x-csrf-token", "csrf-value")];
    assert_eq!(send(&app, "POST", path, &fetch).await.status, 200);
}

#[tokio::test]
async fn the_session_call_hands_out_the_csrf_token() {
    let rig = rig();
    let app = session_router(&rig);
    let reply = get_as(&app, &rig.alice, "/api/bots/v1/session").await;
    assert_eq!(reply.status, 200);
    let body = reply.json();
    assert_eq!(body["user"]["id"], "alice");
    assert_eq!(body["mode"], "session");
    assert_eq!(body["csrf"], "csrf-value");
    assert_eq!(body["capabilities"]["terminal"], false);
    // Without the CSRF cookie the response sets one and returns the same value.
    let plain = format!("arcula_session={}", rig.alice);
    let reply = send(&app, "GET", "/api/bots/v1/session", &[("cookie", plain.as_str())]).await;
    let token = reply.json()["csrf"].as_str().unwrap().to_string();
    assert!(!token.is_empty());
    assert!(reply.headers.get_all("set-cookie").iter().any(|v| v.to_str().unwrap().starts_with(&format!("arcula_csrf={token};"))));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
}

// ---- read API --------------------------------------------------------------------------

#[tokio::test]
async fn the_tree_lists_the_spaces_of_the_account_with_their_bot() {
    let rig = rig();
    let app = session_router(&rig);
    let reply = get_as(&app, &rig.alice, "/api/bots/v1/tree").await;
    assert_eq!(reply.status, 200);
    let tree = reply.json()["tree"].clone();
    let roots: Vec<&str> = tree.as_array().unwrap().iter().map(|n| n["id"].as_str().unwrap()).collect();
    assert_eq!(roots, ["notes", "root"], "{tree}");
    let root = &tree[1];
    assert_eq!(root["label"], "Workspace");
    assert_eq!(root["has_bot"], true);
    assert_eq!(root["provider"], "demo", "the lazy bootstrap gives the default provider");
    let home = &root["children"][0];
    assert_eq!(home["id"], "house");
    assert_eq!(root["children"].as_array().unwrap().len(), 1, "the retired space is not listed: {tree}");
    let garden = &home["children"][0];
    assert_eq!(
        (garden["id"].clone(), garden["provider"].clone(), garden["model"].clone(), garden["has_bot"].clone()),
        (json!("garden"), json!("demo"), json!("demo-1"), json!(true))
    );
    assert_eq!(garden["children"], json!([]));
    assert_eq!(tree[0]["has_bot"], true, "a space of notes only gets its bot from the lazy bootstrap");
    // Nothing of the other account.
    assert!(!reply.body.contains("secret") && !reply.body.contains("Secret"));
    let bob = get_as(&app, &rig.bob, "/api/bots/v1/tree").await.json();
    assert_eq!(bob["tree"].as_array().unwrap().len(), 1);
    assert_eq!(bob["tree"][0]["id"], "secret");
    assert!(!bob.to_string().contains("garden"));
}

#[tokio::test]
async fn messages_come_in_pages_from_the_newest_and_read_oldest_first() {
    let rig = rig();
    let app = session_router(&rig);
    let first = get_as(&app, &rig.alice, "/api/bots/v1/spaces/garden/messages?limit=4").await.json();
    let texts = |page: &Value| -> Vec<String> {
        page["messages"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(texts(&first), ["message 3", "message 4", "message 5", "with events"]);
    let cursor = first["next_before"].as_str().unwrap().to_string();
    let second = get_as(&app, &rig.alice, &format!("/api/bots/v1/spaces/garden/messages?limit=4&before={cursor}")).await.json();
    assert_eq!(texts(&second), ["message 1", "message 2"]);
    assert_eq!(second["next_before"], Value::Null);
    // Shape of one message.
    let last = &first["messages"][3];
    assert_eq!((last["role"].as_str(), last["at"].as_i64()), (Some("assistant"), Some(200)));
    assert!(last["id"].as_str().unwrap().parse::<i64>().is_ok());
    assert_eq!(last["events"][1]["kind"], "note");
    assert!(first["messages"][0].get("events").is_none(), "an empty list of events is left out");
    // Default page holds everything here.
    let all = get_as(&app, &rig.alice, "/api/bots/v1/spaces/garden/messages").await.json();
    assert_eq!(all["messages"].as_array().unwrap().len(), 6);
    assert_eq!(all["next_before"], Value::Null);
    // A space without messages.
    let empty = get_as(&app, &rig.alice, "/api/bots/v1/spaces/house/messages").await.json();
    assert_eq!(empty, json!({ "messages": [], "next_before": null }));
}

#[tokio::test]
async fn bad_pagination_arguments_are_refused_with_the_field() {
    let rig = rig();
    let app = session_router(&rig);
    for (query, field) in [("before=abc", "before"), ("before=-3", "before"), ("before=0", "before"), ("limit=0", "limit"), ("limit=201", "limit"), ("limit=x", "limit")] {
        let reply = get_as(&app, &rig.alice, &format!("/api/bots/v1/spaces/garden/messages?{query}")).await;
        assert_eq!(reply.status, 400, "{query}");
        let body = reply.json();
        assert_eq!((body["error"]["code"].as_str(), body["error"]["field"].as_str()), (Some("invalid"), Some(field)));
    }
}

#[tokio::test]
async fn a_person_only_reaches_their_own_spaces() {
    let rig = rig();
    let app = session_router(&rig);
    // alice asks for bob's space, bob asks for alice's: same answer as for a space that does not exist.
    let ghost = get_as(&app, &rig.alice, "/api/bots/v1/spaces/ghost/messages").await;
    assert_eq!(ghost.status, 404);
    for (session, path) in [
        (&rig.alice, "/api/bots/v1/spaces/secret/messages"),
        (&rig.alice, "/api/bots/v1/spaces/secret/config"),
        (&rig.bob, "/api/bots/v1/spaces/garden/messages"),
        (&rig.bob, "/api/bots/v1/spaces/garden/config"),
        (&rig.alice, "/api/bots/v1/spaces/projects/messages"),
        (&rig.alice, "/api/bots/v1/spaces/projects/config"),
    ] {
        let reply = get_as(&app, session, path).await;
        assert_eq!(reply.status, 404, "{path}");
        assert_eq!(reply.json(), ghost.json());
    }
    let own = get_as(&app, &rig.bob, "/api/bots/v1/spaces/secret/messages").await.json();
    assert_eq!(own["messages"][0]["text"], "bob private message");
    // An account name or a path trick in the space id never selects another account.
    for id in ["..%2Fbob", "alice%2Fsecret", "%2e%2e", "secret%00"] {
        let reply = get_as(&app, &rig.alice, &format!("/api/bots/v1/spaces/{id}/messages")).await;
        assert!(matches!(reply.status, 404 | 400), "{id}: {}", reply.status);
        assert!(!reply.body.contains("bob private"));
    }
}

#[tokio::test]
async fn the_config_gives_the_settings_and_the_inherited_instructions() {
    let rig = rig();
    let app = session_router(&rig);
    let config = get_as(&app, &rig.alice, "/api/bots/v1/spaces/garden/config").await.json();
    assert_eq!(config["provider"], "demo");
    assert_eq!(config["model"], "demo-1");
    assert_eq!(config["effort"], "medium");
    assert_eq!(config["context_tokens"], 8000);
    assert_eq!(config["budget_tokens"], Value::Null);
    assert_eq!((config["has_bot"].clone(), config["inherits"].clone()), (json!(true), json!(true)));
    assert_eq!(config["key_ref"], Value::Null);
    let chain: Vec<(&str, &str)> = config["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["space"].as_str().unwrap(), i["text"].as_str().unwrap()))
        .collect();
    assert_eq!(chain, [("root", "Be concise."), ("house", "Stay in the house."), ("garden", "Water the plants.")]);
    assert_eq!(config["instructions"][0]["label"], "Workspace");
    // A bot that does not inherit stops the chain at itself.
    let conn = Connection::open(account_db(rig.dir.path(), "alice")).unwrap();
    conn.execute("UPDATE bots SET inherits = 0 WHERE space = 'garden'", []).unwrap();
    let config = get_as(&app, &rig.alice, "/api/bots/v1/spaces/garden/config").await.json();
    assert_eq!(config["instructions"].as_array().unwrap().len(), 1);
    // A space without a bot or settings.
    let notes = get_as(&app, &rig.alice, "/api/bots/v1/spaces/notes/config").await.json();
    assert_eq!((notes["has_bot"].clone(), notes["provider"].clone()), (json!(false), Value::Null));
    assert_eq!(notes["instructions"], json!([{ "space": "notes", "label": "notes", "text": "" }]));
}

// ---- local single-user mode --------------------------------------------------------------

fn local(rig: &Rig, account: Option<&str>, peer: [u8; 4]) -> axum::Router {
    router(rig, Runtime::local(TOKEN, account).unwrap(), peer)
}

#[tokio::test]
async fn local_mode_accepts_only_its_token_on_the_loopback_interface() {
    let rig = rig();
    let app = local(&rig, Some("alice"), [127, 0, 0, 1]);
    let bearer = format!("Bearer {TOKEN}");
    let good = [("host", "127.0.0.1:8791"), ("authorization", bearer.as_str())];
    let reply = send(&app, "GET", "/api/bots/v1/session", &good).await;
    assert_eq!(reply.status, 200);
    let body = reply.json();
    assert_eq!((body["mode"].as_str(), body["user"]["id"].as_str(), body["csrf"].clone()), (Some("token"), Some("alice"), Value::Null));
    assert_eq!(send(&app, "GET", "/api/bots/v1/tree", &good).await.json()["tree"].as_array().unwrap().len(), 2);

    for headers in [
        vec![("host", "127.0.0.1:8791")],
        vec![("host", "127.0.0.1:8791"), ("authorization", "Bearer wrong-token-0123456789-abcdefghij")],
        vec![("host", "127.0.0.1:8791"), ("authorization", "Bearer short")],
        vec![("host", "127.0.0.1:8791"), ("authorization", "Basic abc")],
        // A session cookie is not a credential in this mode.
        vec![("host", "127.0.0.1:8791"), ("cookie", "arcula_session=anything")],
    ] {
        let reply = send(&app, "GET", "/api/bots/v1/tree", &headers).await;
        assert_eq!(reply.status, 401, "{headers:?}");
        let body = reply.json();
        assert_eq!(body["auth"]["mode"], "token");
        assert!(body["auth"].get("login_url").is_none());
    }
    for (name, value) in [("origin", "https://evil.test"), ("sec-fetch-site", "cross-site")] {
        let headers = [("host", "127.0.0.1:8791"), ("authorization", bearer.as_str()), (name, value)];
        assert_eq!(send(&app, "GET", "/api/bots/v1/tree", &headers).await.status, 403, "{name}");
    }
}

#[tokio::test]
async fn local_mode_takes_the_token_of_a_websocket_from_the_subprotocol() {
    let rig = rig();
    let app = local(&rig, Some("alice"), [127, 0, 0, 1]);
    let upgrade = |protocols: &'static str| {
        vec![
            ("host", "localhost:8791"),
            ("upgrade", "websocket"),
            ("connection", "Upgrade"),
            ("sec-websocket-protocol", protocols),
        ]
    };
    let path = "/api/bots/v1/spaces/garden/chat";
    assert_eq!(send(&app, "GET", path, &upgrade("scribe.v1")).await.status, 401);
    let wrong = send(&app, "GET", path, &upgrade("scribe.v1, bearer.wrong-token-0123456789-abcdefghij")).await;
    assert_eq!(wrong.status, 401);
    let protocols: &'static str = Box::leak(format!("scribe.v1, bearer.{TOKEN}").into_boxed_str());
    assert_eq!(send(&app, "GET", path, &upgrade(protocols)).await.status, 426);
    let mut foreign = upgrade(protocols);
    foreign.push(("origin", "https://evil.test"));
    assert_eq!(send(&app, "GET", path, &foreign).await.status, 403);
}

#[tokio::test]
async fn local_mode_refuses_what_did_not_arrive_on_this_device() {
    let rig = rig();
    let bearer = format!("Bearer {TOKEN}");
    let on_lan = local(&rig, Some("alice"), [100, 64, 0, 20]);
    let reply = send(&on_lan, "GET", "/api/bots/v1/tree", &[("host", "127.0.0.1:8791"), ("authorization", bearer.as_str())]).await;
    assert_eq!((reply.status, reply.json()["error"]["code"].clone()), (403, json!("not_local")));
    assert_eq!(send(&on_lan, "GET", "/", &[("host", "127.0.0.1:8791")]).await.status, 403);

    let app = local(&rig, Some("alice"), [127, 0, 0, 1]);
    for extra in [("host", "rebind.test"), ("x-forwarded-for", "203.0.113.5"), ("forwarded", "for=203.0.113.5")] {
        let mut headers = vec![("host", "127.0.0.1:8791"), ("authorization", bearer.as_str())];
        headers.retain(|(name, _)| *name != extra.0);
        headers.push(extra);
        let reply = send(&app, "GET", "/api/bots/v1/tree", &headers).await;
        assert_eq!(reply.status, 403, "{extra:?}");
    }
    // The shell is served to this device without a token (the page reads it from the fragment).
    let shell = send(&app, "GET", "/", &[("host", "127.0.0.1:8791")]).await;
    assert_eq!(shell.status, 200);
    assert!(shell.body.contains(r#"<div id="app">"#));
}

#[tokio::test]
async fn local_mode_needs_to_know_which_account_it_stands_for() {
    let rig = rig();
    let bearer = format!("Bearer {TOKEN}");
    let headers = [("host", "127.0.0.1:8791"), ("authorization", bearer.as_str())];
    // Two accounts and none named: refused rather than guessed.
    let app = local(&rig, None, [127, 0, 0, 1]);
    assert_eq!(send(&app, "GET", "/api/bots/v1/tree", &headers).await.status, 401);
    let unknown = local(&rig, Some("mallory"), [127, 0, 0, 1]);
    assert_eq!(send(&unknown, "GET", "/api/bots/v1/tree", &headers).await.status, 401);
    let bob = local(&rig, Some("bob"), [127, 0, 0, 1]);
    let tree = send(&bob, "GET", "/api/bots/v1/tree", &headers).await.json();
    assert_eq!(tree["tree"][0]["id"], "secret");
}

#[tokio::test]
async fn a_signed_in_person_lands_on_the_workspace_and_next_is_honoured_safely() {
    let rig = rig();
    let app = session_router(&rig);
    let session = format!("arcula_session={}", rig.alice);
    // `/` is the workspace once signed in.
    let reply = send(&app, "GET", "/", &[("cookie", session.as_str())]).await;
    assert_eq!(reply.status, 200);
    assert!(reply.body.contains(r#"<div id="app">"#));
    // The sign-in page sends a signed-in person where `next` says, and to `/` by default.
    for (asked, expected) in [
        ("/mem", "/"),
        ("/mem?next=%2F", "/"),
        ("/mem?next=%2Fmem%2Fapp%2Fbases", "/mem/app/bases"),
        ("/mem?next=%2Fapp%2Fbases", "/app/bases"),
        // Not local paths: the default, never the address given.
        ("/mem?next=%2F%2Fexemple.test", "/"),
        ("/mem?next=https%3A%2F%2Fexemple.test", "/"),
        ("/mem?next=%2F%5Cexemple.test", "/"),
        ("/mem?next=javascript%3Aalert(1)", "/"),
        ("/mem?next=%2Fa%0D%0ASet-Cookie%3Ax%3D1", "/"),
        ("/mem?next=%ZZ", "/"),
    ] {
        let reply = send(&app, "GET", asked, &[("cookie", session.as_str())]).await;
        assert_eq!(reply.status, 303, "{asked}");
        assert_eq!(reply.header("location"), Some(expected), "{asked}");
    }
}

#[tokio::test]
async fn memory_pages_share_the_shell_and_embed_in_the_workspace() {
    let rig = rig();
    let app = session_router(&rig);
    let session = format!("arcula_session={}; arcula_csrf=t", rig.alice);
    // Opened on its own: the shared Home / Memory switch, the theme control, the shared tokens.
    let reply = send(&app, "GET", "/mem/app", &[("cookie", session.as_str())]).await;
    assert_eq!(reply.status, 200);
    assert!(reply.body.contains(r#"<nav class="switch""#) && reply.body.contains(r#"class="switch-link" href="/""#), "{}", reply.body);
    assert!(reply.body.contains(r#"class="theme-btn""#) && reply.body.contains("--accent-soft"));
    assert!(reply.body.contains(r#"<a class="brand" href="/">"#));
    assert_eq!(reply.header("x-frame-options"), Some("SAMEORIGIN"));
    assert!(reply.header("content-security-policy").unwrap().contains("frame-ancestors 'self'"));
    // Inside the workspace (iframe, or ?embed=1): no second top bar, no second navigation.
    for headers in [vec![("cookie", session.as_str()), ("sec-fetch-dest", "iframe")], vec![("cookie", session.as_str())]] {
        let path = if headers.len() == 1 { "/mem/app?embed=1" } else { "/mem/app" };
        let reply = send(&app, "GET", path, &headers).await;
        assert_eq!(reply.status, 200);
        assert!(!reply.body.contains(r#"<header class="top">"#) && !reply.body.contains(r#"class="theme-btn""#), "{path}: {}", reply.body);
        assert!(reply.body.contains(r#"id="contenu""#));
    }
    // The workspace may frame same-origin pages and its stylesheet carries the shared tokens.
    let shell = send(&app, "GET", "/", &[("cookie", session.as_str())]).await;
    assert!(shell.header("content-security-policy").unwrap().contains("frame-src 'self'"));
    let css = send(&app, "GET", "/shell.css", &[]).await;
    assert_eq!(css.status, 200);
    assert!(css.body.contains("--accent:") && css.body.contains(".switch-link"));
}
