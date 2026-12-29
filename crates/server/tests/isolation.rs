// SPDX-License-Identifier: AGPL-3.0-only
//! Isolation of web pages between accounts: what one account must neither see,
//! nor open, nor modify at another. Two trial accounts, invented data.

#[path = "common/scratch.rs"]
mod scratch;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

/// The text the second account keeps to itself and the first must never read.
const SECRET: &str = "secret-de-bruno-42";

async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn ok(app: &axum::Router, key: &str, name: &str, args: Value) -> Value {
    let request = Request::post("/mcp")
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string(),
        ))
        .unwrap();
    let (_, body) = send(app, request).await;
    let value: Value = serde_json::from_str(&body).unwrap();
    assert_ne!(value["result"]["isError"], true, "{name}: {value}");
    let text = value["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
}

async fn page(app: &axum::Router, cookie: &str, path: &str) -> (StatusCode, String) {
    let request = Request::get(arcula_server::mem::memory_path(path))
        .header("cookie", cookie)
        .header("accept-language", "fr-FR")
        .body(Body::empty())
        .unwrap();
    send(app, request).await
}

async fn post(app: &axum::Router, cookie: &str, path: &str, body: &str) -> (StatusCode, String) {
    let request = Request::post(path)
        .header("cookie", cookie)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body.to_string()))
        .unwrap();
    send(app, request).await
}

/// The identifier inside a tool answer, whatever shape the answer takes.
fn id_of(value: &Value) -> String {
    value["id"]
        .as_str()
        .or_else(|| value["note"]["id"].as_str())
        .or_else(|| value["fact"]["id"].as_str())
        .or_else(|| value["base"]["id"].as_str())
        .or_else(|| value["ids"][0].as_str())
        .unwrap_or_else(|| panic!("identifier not found in {value}"))
        .to_string()
}

struct Rig {
    app: axum::Router,
    alice: String,
    bruno: String,
    /// Bruno's note, base and file: what alice must not reach.
    note: String,
    base: String,
    file: String,
}

async fn rig() -> Rig {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bruno", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = |name: &str| format!("arcula_session={}; arcula_csrf=c", store.create_session(name, 3600).unwrap());
    let (alice, bruno) = (session("alice"), session("bruno"));
    let (alice_key, _) = store.create_key_full("alice", "poste", "admin", None, None).unwrap();
    let (bruno_key, _) = store.create_key_full("bruno", "poste", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);

    // Each has its own space with the same name: that is where isolation is proven.
    for key in [&alice_key, &bruno_key] {
        ok(&app, key, "space_create", json!({ "name": "docs", "label": "Docs" })).await;
    }
    ok(&app, &alice_key, "remember", json!({ "space": "docs", "text": "note d'alice, la sienne" })).await;
    let mine = ok(&app, &bruno_key, "remember", json!({ "space": "docs", "text": format!("{SECRET} : à moi") })).await;
    let base = ok(
        &app,
        &bruno_key,
        "base_create",
        json!({ "space": "docs", "name": "Arrosage", "columns": [{ "name": "plante", "kind": "text" }] }),
    )
    .await;
    let code = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
    let file = ok(
        &app,
        &bruno_key,
        "file_put",
        json!({ "space": "docs", "name": "secret.txt", "mime": "text/plain", "base64": code(SECRET) }),
    )
    .await;
    Rig { app, alice, bruno, note: id_of(&mine), base: id_of(&base), file: id_of(&file) }
}

#[tokio::test]
async fn another_accounts_note_never_opens() {
    let rig = rig().await;
    // The account that owns it reads it: the refusal that follows is therefore not empty.
    let (status, own) = page(&rig.app, &rig.bruno, &format!("/app/note/docs/{}", rig.note)).await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert!(own.contains(SECRET), "bruno must read his own note: {own}");
    // The other account does not open it and learns none of its text.
    let (status, body) = page(&rig.app, &rig.alice, &format!("/app/note/docs/{}", rig.note)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(!body.contains(SECRET), "another account's note must not leak: {body}");
}

#[tokio::test]
async fn a_space_page_shows_only_your_own_notes() {
    let rig = rig().await;
    let (status, mine) = page(&rig.app, &rig.alice, "/app/space/docs").await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert!(mine.contains("note d'alice"), "alice must see her own: {mine}");
    assert!(!mine.contains(SECRET), "alice's space page must show nothing from bruno: {mine}");
    let (_, his) = page(&rig.app, &rig.bruno, "/app/space/docs").await;
    assert!(his.contains(SECRET), "and bruno sees his own: {his}");
}

#[tokio::test]
async fn search_never_crosses_accounts() {
    let rig = rig().await;
    let (status, found) = page(&rig.app, &rig.alice, "/app/search?q=secret-de-bruno").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert!(!found.contains(SECRET), "alice's search must not find bruno: {found}");
    assert!(!found.contains(&rig.note), "nor link to his note: {found}");
    let (_, his) = page(&rig.app, &rig.bruno, "/app/search?q=secret-de-bruno").await;
    assert!(his.contains(SECRET) || his.contains(&rig.note), "bruno must find his note: {his}");
}

#[tokio::test]
async fn another_accounts_base_never_opens_nor_exports() {
    let rig = rig().await;
    let (status, own) = page(&rig.app, &rig.bruno, &format!("/app/base/docs/{}", rig.base)).await;
    assert_eq!(status, StatusCode::OK, "bruno opens his base: {own}");
    for path in [
        format!("/app/base/docs/{}", rig.base),
        format!("/app/base/docs/{}/grille", rig.base),
        format!("/app/base/docs/{}/export.csv", rig.base),
    ] {
        let (status, body) = page(&rig.app, &rig.alice, &path).await;
        assert_ne!(status, StatusCode::OK, "{path} must not open for alice: {body}");
        assert!(!body.contains(SECRET), "{path} must deliver nothing: {body}");
    }
    // The API of a base that is not hers refuses too.
    let (status, body) = post(&rig.app, &rig.alice, &format!("/app/base/docs/{}/api", rig.base), "csrf=c").await;
    assert_ne!(status, StatusCode::OK, "the API of another account's base does not answer 200: {body}");
}

#[tokio::test]
async fn journal_shows_only_your_own_words() {
    let rig = rig().await;
    // Bruno writes his daily journal; the date is the one the page offers.
    let (_, his_page) = page(&rig.app, &rig.bruno, "/journal").await;
    let date = his_page
        .split("name=\"date\" value=\"")
        .nth(1)
        .and_then(|part| part.split('"').next())
        .expect("the journal page must carry its date")
        .to_string();
    let body = format!("csrf=c&date={date}&text={SECRET}%20dans%20mon%20journal");
    let (status, answer) = post(&rig.app, &rig.bruno, "/journal", &body).await;
    assert!(status.is_redirection() || status == StatusCode::OK, "bruno saves his journal: {answer}");
    let (_, his) = page(&rig.app, &rig.bruno, &format!("/journal?date={date}")).await;
    assert!(his.contains(SECRET), "bruno must find his words: {his}");
    // Alice does not read bruno's journal, even on the same day.
    let (status, mine) = page(&rig.app, &rig.alice, &format!("/journal?date={date}")).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert!(!mine.contains(SECRET), "alice's journal must not contain bruno's words: {mine}");
}

#[tokio::test]
async fn pinning_another_accounts_note_is_refused() {
    let rig = rig().await;
    let path = format!("/app/note/docs/{}/epingler", rig.note);
    let (status, body) = post(&rig.app, &rig.alice, &path, "csrf=c&pinned=1").await;
    assert_ne!(status, StatusCode::OK, "pinning another account's note must be refused: {body}");
    // Bruno's note still stands, with its text.
    let (_, his) = page(&rig.app, &rig.bruno, &format!("/app/note/docs/{}", rig.note)).await;
    assert!(his.contains(SECRET), "{his}");
}

#[tokio::test]
async fn removing_another_accounts_file_is_refused() {
    let rig = rig().await;
    // Bruno downloads his file: it exists, and its content is his.
    let (status, got) = page(&rig.app, &rig.bruno, &format!("/app/files/docs/telecharger?fichier={}", rig.file)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got, SECRET);
    // Alice does not download it and does not remove it.
    let (status, body) = page(&rig.app, &rig.alice, &format!("/app/files/docs/telecharger?fichier={}", rig.file)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let body = format!("csrf=c&fichier={}", rig.file);
    let (status, answer) = post(&rig.app, &rig.alice, "/app/files/docs/retirer", &body).await;
    assert_ne!(status, StatusCode::OK, "removing another account's file must be refused: {answer}");
    // The file is still there for its owner.
    let (status, got) = page(&rig.app, &rig.bruno, &format!("/app/files/docs/telecharger?fichier={}", rig.file)).await;
    assert_eq!((status, got.as_str()), (StatusCode::OK, SECRET), "bruno's file must not have been removed");
}
