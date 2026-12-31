// SPDX-License-Identifier: AGPL-3.0-only
//! Notes, files and search routes of the Scribe 2 interface: the perimeter (403 outside the folder,
//! 404 for a folder of another account), the note actions with their undo, the file actions that
//! keep the content, and accent-insensitive search. A throwaway instance with invented data.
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
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
}

fn space(store: &mut Store, account: &str, name: &str, parent: Option<&str>) {
    store
        .append(account, name, EventKind::SpaceCreated, "test", json!({}))
        .unwrap();
    store
        .append(
            account,
            name,
            EventKind::SpaceLabeled,
            "test",
            json!({ "label": name, "parent": parent }),
        )
        .unwrap();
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
    for (name, parent) in [
        ("assistants", None),
        ("root", None),
        ("house", Some("root")),
        ("garden", Some("house")),
        ("projects", Some("root")),
    ] {
        space(&mut memory, "alice", name, parent);
    }
    drop(memory);
    let mut memory = app.memory("bob").unwrap();
    space(&mut memory, "bob", "secret", None);
    drop(memory);
    Rig {
        _dir: dir,
        app,
        alice,
        bob,
    }
}

fn router(rig: &Rig) -> axum::Router {
    arcula_server::router_with_bots(rig.app.clone(), Runtime::session()).layer(axum::Extension(
        ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242))),
    ))
}

async fn call(
    app: &axum::Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Reply {
    let mut request = Request::builder()
        .method(Method::from_bytes(method.as_bytes()).unwrap())
        .uri(path);
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        request = request.header("host", HOST);
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let body = match body {
        Some(value) => Body::from(value.to_string()),
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

/// A call of the signed-in person, as the front-end makes it.
async fn as_person(
    app: &axum::Router,
    session: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Reply {
    let cookie = format!("arcula_session={session}; arcula_csrf=csrf-value");
    let headers = [
        ("cookie", cookie.as_str()),
        ("origin", "https://scribe.test"),
        ("x-csrf-token", "csrf-value"),
        ("content-type", "application/json"),
    ];
    call(app, method, path, &headers, body).await
}

fn notes(space: &str, rest: &str) -> String {
    format!("/api/bots/v1/spaces/{space}/notes{rest}")
}

fn files(space: &str, rest: &str) -> String {
    format!("/api/bots/v1/spaces/{space}/files{rest}")
}

async fn write_note(app: &axum::Router, rig: &Rig, space: &str, text: &str) -> String {
    let reply = as_person(
        app,
        &rig.alice,
        "POST",
        &notes(space, ""),
        Some(json!({ "text": text, "tags": ["t"] })),
    )
    .await;
    assert!(reply.status == 201 || reply.status == 200, "{}", reply.body);
    reply.json()["id"].as_str().unwrap().to_string()
}

async fn upload(app: &axum::Router, rig: &Rig, space: &str, name: &str, bytes: &str) -> Reply {
    let cookie = format!("arcula_session={}; arcula_csrf=csrf-value", rig.alice);
    let path = files(space, &format!("?name={name}"));
    let headers = [
        ("cookie", cookie.as_str()),
        ("origin", "https://scribe.test"),
        ("x-csrf-token", "csrf-value"),
        ("content-type", "text/plain"),
    ];
    let mut request = Request::builder()
        .method("POST")
        .uri(path)
        .header("host", HOST);
    for (key, value) in headers {
        request = request.header(key, value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(bytes.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

async fn upload_attachment(app: &axum::Router, rig: &Rig, space: &str, name: &str, bytes: &[u8]) -> Reply {
    let cookie = format!("arcula_session={}; arcula_csrf=csrf-value", rig.alice);
    let path = format!("/api/bots/v1/spaces/{space}/attachments?name={name}");
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header("host", HOST)
        .header("cookie", cookie)
        .header("origin", "https://scribe.test")
        .header("x-csrf-token", "csrf-value")
        .header("content-type", "application/octet-stream");
    let response = app
        .clone()
        .oneshot(request.body(Body::from(bytes.to_vec())).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

#[tokio::test]
async fn notes_list_filter_and_search_ignore_accents() {
    let rig = rig();
    let app = router(&rig);
    write_note(
        &app,
        &rig,
        "garden",
        "Café, thé et crème\nDes œufs frais pour l’été",
    )
    .await;
    write_note(&app, &rig, "house", "Réunion du jardin\nOrdre du jour").await;
    write_note(&app, &rig, "projects", "Elsewhere\nNot in the house").await;
    let list = as_person(
        &app,
        &rig.alice,
        "GET",
        &notes("house", "?q=CAFE+ete"),
        None,
    )
    .await
    .json();
    assert_eq!(list["total"], json!(1));
    assert_eq!(list["items"][0]["space"], json!("garden"));
    let all = as_person(&app, &rig.alice, "GET", &notes("house", ""), None)
        .await
        .json();
    assert_eq!(all["total"], json!(2), "the subtree only: {all}");
    assert_eq!(all["counts"]["garden"], json!(1));
    let found = as_person(
        &app,
        &rig.alice,
        "GET",
        "/api/bots/v1/search?q=reunion",
        None,
    )
    .await
    .json();
    assert_eq!(found["notes"].as_array().unwrap().len(), 1);
    assert_eq!(found["notes"][0]["place"], json!("root / house"));
    let nothing = as_person(&app, &rig.alice, "GET", "/api/bots/v1/search?q=", None)
        .await
        .json();
    assert_eq!(nothing["notes"], json!([]));
}

#[tokio::test]
async fn a_note_outside_the_folder_is_refused_and_another_account_does_not_exist() {
    let rig = rig();
    let app = router(&rig);
    let elsewhere = write_note(&app, &rig, "projects", "Elsewhere\nBody").await;
    let inside = write_note(&app, &rig, "garden", "Inside\nBody").await;
    for (method, rest) in [
        ("GET", ""),
        ("GET", "/history"),
        ("POST", "/retire"),
        ("POST", "/pin"),
        ("POST", "/restore"),
    ] {
        let reply = as_person(
            &app,
            &rig.alice,
            method,
            &notes("house", &format!("/{elsewhere}{rest}")),
            Some(json!({ "pinned": true })),
        )
        .await;
        assert_eq!(reply.status, 403, "{method} {rest}: {}", reply.body);
        assert_eq!(reply.code(), "outside_scope");
    }
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "GET",
            &notes("house", &format!("/{inside}")),
            None
        )
        .await
        .status,
        200
    );
    assert_eq!(
        as_person(&app, &rig.alice, "GET", &notes("nowhere", ""), None)
            .await
            .status,
        404
    );
    assert_eq!(
        as_person(&app, &rig.alice, "GET", &notes("secret", ""), None)
            .await
            .status,
        404,
        "a folder of another account"
    );
    assert_eq!(
        as_person(&app, &rig.bob, "GET", &notes("house", ""), None)
            .await
            .status,
        404
    );
    let moved = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("garden", &format!("/{inside}/move")),
        Some(json!({ "to": "secret" })),
    )
    .await;
    assert_eq!(
        moved.status, 404,
        "the destination must be a folder of the account: {}",
        moved.body
    );
}

#[tokio::test]
async fn a_note_is_edited_pinned_moved_retired_and_restored() {
    let rig = rig();
    let app = router(&rig);
    let id = write_note(&app, &rig, "garden", "Tomatoes\nSow in March").await;
    let edited = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("garden", &format!("/{id}")),
        Some(json!({ "text": "Tomatoes\nSow in April", "reason": "test", "expected_version": 1 })),
    )
    .await;
    assert_eq!(edited.status, 200, "{}", edited.body);
    let first = id.clone();
    // An edit may start a new note: the answer names the one to use from now on.
    let id = edited.json()["note"]["id"].as_str().unwrap().to_string();
    let stale = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("garden", &format!("/{first}")),
        Some(json!({ "text": "Late", "reason": "test", "expected_version": 1 })),
    )
    .await;
    assert_eq!(stale.status, 409, "{}", stale.body);
    assert_eq!(stale.code(), "conflict");
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "GET",
            &notes("garden", &format!("/{first}")),
            None
        )
        .await
        .status,
        200,
        "an old link still opens"
    );
    let pinned = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("garden", &format!("/{id}/pin")),
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(pinned.json()["note"]["pinned"], json!(true));
    let tagged = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("garden", &format!("/{id}/tags")),
        Some(json!({ "tags": ["a", "b"] })),
    )
    .await;
    assert_eq!(tagged.json()["note"]["tags"], json!(["a", "b"]));
    let moved = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("garden", &format!("/{id}/move")),
        Some(json!({ "to": "projects" })),
    )
    .await;
    assert_eq!(moved.status, 200, "{}", moved.body);
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "GET",
            &notes("projects", &format!("/{id}")),
            None
        )
        .await
        .status,
        200
    );
    let back = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("projects", &format!("/{id}/move")),
        Some(json!({ "to": "garden" })),
    )
    .await;
    assert_eq!(back.status, 200, "the undo of a move: {}", back.body);
    let retired = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("garden", &format!("/{id}/retire")),
        Some(json!({ "reason": "test" })),
    )
    .await;
    assert_eq!(retired.status, 200, "{}", retired.body);
    let list = as_person(&app, &rig.alice, "GET", &notes("garden", ""), None)
        .await
        .json();
    assert_eq!(list["total"], json!(0));
    let gone = as_person(
        &app,
        &rig.alice,
        "GET",
        &notes("garden", "?status=retired"),
        None,
    )
    .await
    .json();
    assert_eq!(gone["total"], json!(1));
    let restored = as_person(
        &app,
        &rig.alice,
        "POST",
        &notes("garden", &format!("/{id}/restore")),
        None,
    )
    .await;
    assert_eq!(restored.status, 200, "{}", restored.body);
    assert_eq!(
        as_person(&app, &rig.alice, "GET", &notes("garden", ""), None)
            .await
            .json()["total"],
        json!(1)
    );
    let history = as_person(
        &app,
        &rig.alice,
        "GET",
        &notes("garden", &format!("/{id}/history")),
        None,
    )
    .await
    .json();
    assert!(history["versions"].as_array().unwrap().len() >= 2);
}

#[tokio::test]
async fn files_stay_inside_the_subtree_and_actions_keep_the_content() {
    let rig = rig();
    let app = router(&rig);
    let mine = upload(&app, &rig, "garden", "plan.txt", "hello").await;
    assert_eq!(mine.status, 201, "{}", mine.body);
    let id = mine.json()["id"].as_str().unwrap().to_string();
    let theirs = upload(&app, &rig, "projects", "budget.txt", "secret").await;
    assert_eq!(theirs.status, 201, "{}", theirs.body);
    let other = theirs.json()["id"].as_str().unwrap().to_string();
    // reading
    let level = as_person(&app, &rig.alice, "GET", &files("house", ""), None)
        .await
        .json();
    assert_eq!(
        level["files"],
        json!([]),
        "a level shows its own files, sub-folders are listed apart"
    );
    assert_eq!(level["folders"][0]["id"], json!("garden"));
    assert_eq!(level["folders"][0]["files"], json!(1));
    let search = as_person(&app, &rig.alice, "GET", &files("house", "?q=PLAN"), None)
        .await
        .json();
    assert_eq!(search["total"], json!(1));
    assert_eq!(
        as_person(&app, &rig.alice, "GET", &files("house", "?q=budget"), None)
            .await
            .json()["total"],
        json!(0)
    );
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "GET",
            &files("garden", &format!("/{id}/content")),
            None
        )
        .await
        .body,
        "hello"
    );
    // the perimeter
    for rest in [
        format!("?in=projects"),
        format!("?in=root"),
        format!("/{other}"),
        format!("/{other}/content"),
    ] {
        let reply = as_person(&app, &rig.alice, "GET", &files("house", &rest), None).await;
        assert_eq!(reply.status, 403, "{rest}: {}", reply.body);
        assert_eq!(reply.code(), "outside_scope");
    }
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "POST",
            &files("house", &format!("/{other}/trash")),
            None
        )
        .await
        .status,
        403
    );
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "POST",
            &files("house", &format!("/{other}/rename")),
            Some(json!({ "name": "x.txt" }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "POST",
            &files("house", &format!("/{id}/move")),
            Some(json!({ "to": "projects" }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        upload(&app, &rig, "garden", "../escape.txt", "x")
            .await
            .status,
        400
    );
    let outside_upload = {
        let cookie = format!("arcula_session={}; arcula_csrf=csrf-value", rig.alice);
        let request = Request::builder()
            .method("POST")
            .uri(files("house", "?name=a.txt&in=projects"))
            .header("host", HOST)
            .header("cookie", cookie)
            .header("origin", "https://scribe.test")
            .header("x-csrf-token", "csrf-value")
            .body(Body::from("x"))
            .unwrap();
        app.clone()
            .oneshot(request)
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    assert_eq!(outside_upload, 403);
    // the global view lists everything, the folder routes do not
    let global = as_person(&app, &rig.alice, "GET", "/api/bots/v1/files", None)
        .await
        .json();
    assert_eq!(global["total"], json!(2));
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "GET",
            &format!("/api/bots/v1/files/{other}/content"),
            None
        )
        .await
        .body,
        "secret"
    );
    assert_eq!(
        as_person(&app, &rig.bob, "GET", "/api/bots/v1/files", None)
            .await
            .json()["total"],
        json!(0),
        "another account sees nothing"
    );
    // rename, move inside, trash and undo: same id, same content
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "POST",
            &files("house", &format!("/{id}/rename")),
            Some(json!({ "name": "plan-2.txt" }))
        )
        .await
        .status,
        200
    );
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "POST",
            &files("house", &format!("/{id}/rename")),
            Some(json!({ "name": "a/b" }))
        )
        .await
        .status,
        400
    );
    let moved = as_person(
        &app,
        &rig.alice,
        "POST",
        &files("house", &format!("/{id}/move")),
        Some(json!({ "to": "house" })),
    )
    .await;
    assert_eq!(moved.status, 200, "{}", moved.body);
    assert_eq!(moved.json()["file"]["space"], json!("house"));
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "GET",
            &files("house", &format!("/{id}/content")),
            None
        )
        .await
        .body,
        "hello"
    );
    let trashed = as_person(
        &app,
        &rig.alice,
        "POST",
        &files("house", &format!("/{id}/trash")),
        None,
    )
    .await;
    assert_eq!(trashed.status, 200);
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "GET",
            &files("house", &format!("/{id}/content")),
            None
        )
        .await
        .status,
        404
    );
    let restored = as_person(
        &app,
        &rig.alice,
        "POST",
        &files("house", &format!("/{id}/restore")),
        None,
    )
    .await;
    assert_eq!(restored.status, 200, "{}", restored.body);
    assert_eq!(restored.json()["file"]["name"], json!("plan-2.txt"));
    assert_eq!(
        as_person(
            &app,
            &rig.alice,
            "GET",
            &files("house", &format!("/{id}/content")),
            None
        )
        .await
        .body,
        "hello"
    );
    // a name that is taken is refused, not overwritten
    upload(&app, &rig, "house", "plan-2.txt", "other").await;
    let clash = as_person(
        &app,
        &rig.alice,
        "POST",
        &files("house", &format!("/{id}/rename")),
        Some(json!({ "name": "plan-2.txt" })),
    )
    .await;
    assert_eq!(clash.status, 409);
}

#[tokio::test]
async fn the_code_map_is_only_offered_to_a_linked_folder() {
    let rig = rig();
    let app = router(&rig);
    let reply = as_person(
        &app,
        &rig.alice,
        "GET",
        "/api/bots/v1/spaces/garden/code",
        None,
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json(), json!({ "linked": false }));
}


#[tokio::test]
async fn chat_attachments_respect_type_size_and_the_folder() {
    let rig = rig();
    let app = router(&rig);
    let ok = upload_attachment(&app, &rig, "house", "notes.txt", b"hello attachment").await;
    assert_eq!(ok.status, 201, "{}", ok.body);
    let saved = ok.json();
    let id = saved["id"].as_str().unwrap().to_string();
    assert_eq!(saved["file"]["name"], "notes.txt");
    assert_eq!(saved["file"]["mime"], "text/plain");
    assert_eq!(
        as_person(&app, &rig.alice, "GET", &files("house", &format!("/{id}/content")), None)
            .await
            .body,
        "hello attachment"
    );

    let refused_type = upload_attachment(&app, &rig, "house", "tool.exe", b"binary").await;
    assert_eq!(refused_type.status, 400, "{}", refused_type.body);
    assert_eq!(refused_type.code(), "unsupported_type");

    let empty = upload_attachment(&app, &rig, "house", "empty.txt", b"").await;
    assert_eq!(empty.status, 400, "{}", empty.body);
    assert_eq!(empty.code(), "invalid");

    let bad_name = upload_attachment(&app, &rig, "house", "..%2Fescape.txt", b"x").await;
    assert_eq!(bad_name.status, 400, "{}", bad_name.body);
    assert_eq!(bad_name.code(), "invalid");

    let big = vec![b'a'; (10 * 1024 * 1024) + 1];
    let too_large = upload_attachment(&app, &rig, "house", "big.txt", &big).await;
    assert_eq!(too_large.status, 413, "{}", too_large.body);
    assert_eq!(too_large.code(), "too_large");

    let other_account = upload_attachment(&app, &rig, "secret", "notes.txt", b"nope").await;
    assert_eq!(other_account.status, 404, "{}", other_account.body);
    assert_eq!(other_account.code(), "not_found");
}
