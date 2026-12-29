// SPDX-License-Identifier: AGPL-3.0-only
//! The explorer renames, moves, trashes and restores files, tables, dashboards and folders.
//! Invented data only.
#[path = "common/scratch.rs"]
mod scratch;
use arcula_core::store::NewEvent;
use arcula_core::EventKind;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

struct Site {
    app: axum::Router,
    key: String,
    alice: String,
    bruno: String,
}

async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, String, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let location = response.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string(), location)
}

impl Site {
    async fn tool(&self, name: &str, args: Value) -> Value {
        let request = Request::post("/mcp")
            .header("authorization", format!("Bearer {}", self.key))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string(),
            ))
            .unwrap();
        let (_, body, _) = send(&self.app, request).await;
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_ne!(value["result"]["isError"], true, "{name}: {value}");
        let text = value["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
    }

    async fn page(&self, path: &str) -> String {
        let request = Request::get(arcula_server::mem::memory_path(path)).header("cookie", &self.alice).header("accept-language", "en-US").body(Body::empty()).unwrap();
        send(&self.app, request).await.1
    }

    async fn post_as(&self, cookie: &str, path: &str, form: &str) -> (StatusCode, String, String) {
        let request = Request::post(path)
            .header("cookie", cookie)
            .header("accept-language", "en-US")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("csrf=c&{form}")))
            .unwrap();
        send(&self.app, request).await
    }

    /// Posts and follows the redirect, which must happen.
    async fn done(&self, path: &str, form: &str) -> String {
        let (status, body, location) = self.post_as(&self.alice, path, form).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{path} {form}: {body}");
        self.page(&location).await
    }

    async fn refused(&self, path: &str, form: &str, why: &str) {
        let (status, body, _) = self.post_as(&self.alice, path, form).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path} {form}: {body}");
        assert!(body.contains(why), "{why}: {body}");
    }

    /// The names drawn in a folder.
    async fn names(&self, space: &str) -> Vec<String> {
        names(&self.page(&format!("/app/explorer/{space}")).await)
    }

    async fn has(&self, space: &str, name: &str) -> bool {
        self.names(space).await.iter().any(|n| n == name)
    }

    /// The key of the item of that name in a folder.
    async fn key_of(&self, space: &str, name: &str) -> String {
        let body = self.page(&format!("/app/explorer/{space}")).await;
        let tile = body
            .split("<li>")
            .find(|part| part.contains(&format!("<span class=\"xp-name\" title=\"{name}\">")))
            .unwrap_or_else(|| panic!("{name} not in {space}: {body}"));
        let sel = tile.split("sel=").nth(1).unwrap().split(['"', '&']).next().unwrap();
        sel.replace("%3A", ":")
    }
}

fn names(body: &str) -> Vec<String> {
    body.split("<span class=\"xp-name\" title=\"").skip(1).map(|part| part.split('"').next().unwrap().to_string()).collect()
}

fn code(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text)
}

/// Two folders and a vault, with an imported dashboard in "shelf".
async fn site() -> Site {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let mut store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bruno", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = |name: &str| format!("arcula_session={}; arcula_csrf=c", store.create_session(name, 3600).unwrap());
    let (alice, bruno) = (session("alice"), session("bruno"));
    let (key, _) = store.create_key_full("alice", "desk", "admin", None, None).unwrap();
    let app = scratch::keep(arcula_server::router_at(store, true, path.clone()), guard);
    let site = Site { app, key, alice, bruno };
    site.tool("space_create", json!({ "name": "house", "label": "House" })).await;
    site.tool("space_create", json!({ "name": "shelf", "label": "Shelf", "parent": "house" })).await;
    site.tool("space_create", json!({ "name": "cellar", "label": "Cellar", "parent": "house" })).await;
    site
}

async fn put(site: &Site, space: &str, name: &str, mime: &str, text: &str) -> String {
    let made = site.tool("file_put", json!({ "space": space, "name": name, "mime": mime, "base64": code(text) })).await;
    made["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_file_is_renamed_moved_trashed_and_restored_with_the_same_identifier() {
    let site = site().await;
    let id = put(&site, "shelf", "plan.txt", "text/plain", "a plan").await;
    put(&site, "shelf", "other.txt", "text/plain", "other").await;
    let key = format!("f:{id}");
    assert_eq!(site.key_of("shelf", "plan.txt").await, key);
    let panel = site.page(&format!("/app/explorer/shelf?sel={key}")).await;
    for button in ["Rename", "Move…", "Move to trash"] {
        assert!(panel.contains(button), "{button}: {panel}");
    }

    site.refused("/app/explorer/shelf/renommer", &format!("id={key}&titre=other.txt"), "already used").await;
    site.refused("/app/explorer/shelf/renommer", &format!("id={key}&titre=a%2Fb"), "not accepted").await;
    site.refused("/app/explorer/shelf/renommer", &format!("id={key}&titre=plan.app.html"), "cannot be added or removed").await;
    let renamed = site.done("/app/explorer/shelf/renommer", &format!("id={key}&titre=floor.txt")).await;
    assert!(renamed.contains("Renamed."), "{renamed}");
    assert!(renamed.contains("name=\"titre\" value=\"plan.txt\""), "undo offered: {renamed}");
    assert!(site.has("shelf", "floor.txt").await);
    site.done("/app/explorer/shelf/renommer", &format!("id={key}&titre=plan.txt&annule=1")).await;
    assert!(site.has("shelf", "plan.txt").await);

    let confirm = site.page(&format!("/app/explorer/shelf?sel={key}&aller=cellar")).await;
    assert!(confirm.contains("The same people have access"), "{confirm}");
    let moved = site.done("/app/explorer/shelf/deplacer", &format!("id={key}&vers=cellar")).await;
    assert!(moved.contains("Moved to Cellar."), "{moved}");
    assert!(!site.has("shelf", "plan.txt").await);
    assert!(site.has("cellar", "plan.txt").await);
    let trash = site.page("/app/explorer/shelf/corbeille").await;
    assert!(!trash.contains("plan.txt"), "a moved file is not in the trash: {trash}");
    assert_eq!(site.tool("file_get", json!({ "id": id })).await["space"], "cellar");
    let back = site.done("/app/explorer/cellar/deplacer", &format!("id={key}&vers=shelf&retour=1")).await;
    assert!(back.contains("Moved back to Shelf."), "{back}");
    assert!(site.has("shelf", "plan.txt").await && !site.has("cellar", "plan.txt").await);

    let gone = site.done("/app/explorer/shelf/corbeille", &format!("id={key}&geste=jeter")).await;
    assert!(gone.contains("Moved to trash."), "{gone}");
    assert!(!site.has("shelf", "plan.txt").await);
    assert!(site.page("/app/explorer/shelf/corbeille").await.contains("plan.txt"));
    assert!(!site.page("/app/explorer/cellar/corbeille").await.contains("plan.txt"));
    let restored = site.done("/app/explorer/shelf/corbeille", &format!("id={key}&geste=restaurer")).await;
    assert!(restored.contains("Restored."), "{restored}");
    assert_eq!(site.key_of("shelf", "plan.txt").await, key);
    assert_eq!(site.tool("file_get", json!({ "id": id })).await["base64"], code("a plan"));

    // A file cannot come back over another one of the same name.
    site.done("/app/explorer/shelf/corbeille", &format!("id={key}&geste=jeter")).await;
    put(&site, "shelf", "plan.txt", "text/plain", "a newer plan").await;
    site.refused("/app/explorer/shelf/corbeille", &format!("id={key}&geste=restaurer"), "already used").await;
}

#[tokio::test]
async fn a_table_keeps_its_rows_and_its_identifier_through_every_action() {
    let site = site().await;
    let made = site.tool("base_create", json!({ "space": "shelf", "name": "Tools", "columns": [{ "name": "tool", "kind": "text" }] })).await;
    let id = made["id"].as_str().unwrap().to_string();
    site.tool("base_add", json!({ "base": id, "rows": [{ "values": { "tool": "Saw" } }] })).await;
    let key = format!("t:{id}");
    let rows = || async { site.tool("base_rows", json!({ "base": id })).await.to_string() };

    let renamed = site.done("/app/explorer/shelf/renommer", &format!("id={key}&titre=Workshop")).await;
    assert!(renamed.contains("Renamed."), "{renamed}");
    assert!(site.has("shelf", "Workshop").await);
    assert!(rows().await.contains("Saw"));

    site.done("/app/explorer/shelf/deplacer", &format!("id={key}&vers=cellar")).await;
    assert!(!site.has("shelf", "Workshop").await);
    assert!(site.has("cellar", "Workshop").await);
    site.tool("base_add", json!({ "base": id, "rows": [{ "values": { "tool": "Plane" } }] })).await;
    let held = rows().await;
    assert!(held.contains("Saw") && held.contains("Plane"), "{held}");
    site.done("/app/explorer/cellar/deplacer", &format!("id={key}&vers=shelf&retour=1")).await;

    site.done("/app/explorer/shelf/corbeille", &format!("id={key}&geste=jeter")).await;
    assert!(!site.has("shelf", "Workshop").await);
    assert!(site.page("/app/explorer/shelf/corbeille").await.contains("Workshop"));
    site.done("/app/explorer/shelf/corbeille", &format!("id={key}&geste=restaurer")).await;
    assert_eq!(site.key_of("shelf", "Workshop").await, key);
    let held = rows().await;
    assert!(held.contains("Saw") && held.contains("Plane"), "{held}");
}

#[tokio::test]
async fn a_dashboard_file_is_renamed_moved_trashed_and_restored() {
    let site = site().await;
    let manifest = json!({ "version": 1, "title": "Garden", "cards": [] }).to_string();
    let id = put(&site, "shelf", "garden.dashboard.json", "application/json", &manifest).await;
    let key = format!("b:{id}");
    assert_eq!(site.key_of("shelf", "Garden").await, key);

    site.done("/app/explorer/shelf/renommer", &format!("id={key}&titre=Orchard")).await;
    assert_eq!(site.key_of("shelf", "Orchard").await, key);
    site.done("/app/explorer/shelf/deplacer", &format!("id={key}&vers=cellar")).await;
    assert_eq!(site.key_of("cellar", "Orchard").await, key);
    assert!(site.names("shelf").await.is_empty());
    site.done("/app/explorer/cellar/corbeille", &format!("id={key}&geste=jeter")).await;
    assert!(site.names("cellar").await.is_empty());
    assert!(site.page("/app/explorer/cellar/corbeille").await.contains("Orchard"));
    site.done("/app/explorer/cellar/corbeille", &format!("id={key}&geste=restaurer")).await;
    assert_eq!(site.key_of("cellar", "Orchard").await, key);
}

#[tokio::test]
async fn a_table_read_by_a_dashboard_stays_with_it() {
    let site = site().await;
    let made = site.tool("base_create", json!({ "space": "shelf", "name": "Seeds", "columns": [{ "name": "seed", "kind": "text" }] })).await;
    let id = made["id"].as_str().unwrap().to_string();
    let manifest = json!({ "version": 1, "title": "Sowing", "cards": [{ "title": "All", "kind": "table", "base": id, "columns": ["seed"] }] });
    let board = put(&site, "shelf", "sowing.dashboard.json", "application/json", &manifest.to_string()).await;
    let (table, board) = (format!("t:{id}"), format!("b:{board}"));
    site.refused("/app/explorer/shelf/deplacer", &format!("id={table}&vers=cellar"), "Sowing").await;
    site.refused("/app/explorer/shelf/corbeille", &format!("id={table}&geste=jeter"), "Sowing").await;
    site.refused("/app/explorer/shelf/deplacer", &format!("id={board}&vers=cellar"), "reads tables").await;
    assert!(site.has("shelf", "Seeds").await && site.has("shelf", "Sowing").await);
}

#[tokio::test]
async fn a_folder_is_renamed_moved_and_only_trashed_when_empty() {
    let site = site().await;
    let id = put(&site, "shelf", "plan.txt", "text/plain", "a plan").await;
    let inside = site.page("/app/explorer/shelf").await;
    assert!(inside.contains("This folder…"), "{inside}");
    assert!(!site.page("/app/explorer/house").await.contains("This folder…"), "a vault has no folder actions");

    let renamed = site.done("/app/explorer/house/renommer", "id=d:shelf&titre=Attic").await;
    assert!(renamed.contains("Renamed.") && renamed.contains("value=\"Shelf\""), "{renamed}");
    assert!(site.has("house", "Attic").await);
    site.refused("/app/explorer/house/renommer", "id=d:shelf&titre=cellar", "already used").await;

    let moved = site.done("/app/explorer/house/deplacer", "id=d:shelf&vers=cellar").await;
    assert!(moved.contains("Moved to Cellar."), "{moved}");
    assert!(site.has("cellar", "Attic").await && !site.has("house", "Attic").await);
    site.done("/app/explorer/cellar/deplacer", "id=d:shelf&vers=house&retour=1").await;
    assert!(site.has("house", "Attic").await);
    // Never inside itself.
    site.tool("space_create", json!({ "name": "box", "label": "Box", "parent": "shelf" })).await;
    let (status, _, _) = site.post_as(&site.alice, "/app/explorer/house/deplacer", "id=d:shelf&vers=box").await;
    assert_eq!(status, StatusCode::CONFLICT);
    site.done("/app/explorer/shelf/corbeille", "id=d:box&geste=jeter").await;

    site.refused("/app/explorer/house/corbeille", "id=d:shelf&geste=jeter", "not empty").await;
    site.done("/app/explorer/shelf/corbeille", &format!("id=f:{id}&geste=jeter")).await;
    let gone = site.done("/app/explorer/house/corbeille", "id=d:shelf&geste=jeter").await;
    assert!(gone.contains("Moved to trash."), "{gone}");
    assert!(!site.has("house", "Attic").await);
    assert!(site.page("/app/explorer/house/corbeille").await.contains("Attic"));
    site.done("/app/explorer/house/corbeille", "id=d:shelf&geste=restaurer").await;
    assert!(site.has("house", "Attic").await);
    // What was in its trash is still there.
    assert!(site.page("/app/explorer/shelf/corbeille").await.contains("plan.txt"));
}

#[tokio::test]
async fn a_folder_says_it_is_one_in_the_list() {
    let site = site().await;
    put(&site, "shelf", "plan.txt", "text/plain", "a plan").await;
    let list = site.page("/app/explorer/house?v=liste").await;
    assert!(list.contains("<span class=\"xp-detail\">Folder · 1 item</span>"), "{list}");
    let grid = site.page("/app/explorer/house").await;
    assert!(grid.contains("<span class=\"xp-detail\">1 item</span>"), "{grid}");
}

#[tokio::test]
async fn another_account_and_another_folder_change_nothing() {
    let site = site().await;
    let id = put(&site, "shelf", "plan.txt", "text/plain", "a plan").await;
    for (path, form) in [
        ("/app/explorer/shelf/renommer", format!("id=f:{id}&titre=x.txt")),
        ("/app/explorer/shelf/corbeille", format!("id=f:{id}&geste=jeter")),
        ("/app/explorer/shelf/deplacer", format!("id=f:{id}&vers=cellar")),
    ] {
        let (status, _, _) = site.post_as(&site.bruno, path, &form).await;
        assert_ne!(status, StatusCode::SEE_OTHER, "{path}");
    }
    site.refused("/app/explorer/cellar/corbeille", &format!("id=f:{id}&geste=jeter"), "no longer here").await;
    let request = Request::post("/app/explorer/shelf/corbeille")
        .header("cookie", &site.alice)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(format!("csrf=wrong&id=f:{id}&geste=jeter")))
        .unwrap();
    assert_eq!(send(&site.app, request).await.0, StatusCode::FORBIDDEN);
    assert!(site.has("shelf", "plan.txt").await);
}

/// A dashboard kept by the journal, without a file, follows the same actions; the replay of
/// the journal alone gives the same state.
#[test]
fn the_journal_replays_moves_renames_and_the_trash() {
    let (dir, _guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let mut store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let event = |space: &str, kind: EventKind, payload: Value| NewEvent {
        account: "alice".into(),
        space: space.into(),
        kind,
        at: 1_700_000_000,
        actor: "web".into(),
        payload,
    };
    let columns = json!([{ "name": "tool", "kind": "text" }]);
    let manifest = json!({ "version": 1, "title": "Kept", "cards": [] });
    store
        .append_batch(vec![
            event("shelf", EventKind::BaseCreated, json!({ "id": "t1", "name": "Tools", "columns": columns })),
            event("shelf", EventKind::RowsAdded, json!({ "base": "t1", "rows": [{ "id": "r1", "values": { "tool": "Saw" } }] })),
            event("cellar", EventKind::BaseCreated, json!({ "id": "t1", "name": "Tools", "columns": columns, "moved_from": "shelf" })),
            event("cellar", EventKind::BaseCreated, json!({ "id": "t1", "name": "Bench", "columns": columns, "renamed": true })),
            event("shelf", EventKind::DashboardImported, json!({ "id": "d1", "title": "Kept", "definition": manifest })),
            event("cellar", EventKind::DashboardImported, json!({ "id": "d1", "title": "Kept", "definition": manifest, "moved_from": "shelf" })),
            event("cellar", EventKind::DashboardImported, json!({ "id": "d1", "title": "Kept", "definition": manifest, "trashed": true })),
        ])
        .unwrap();
    let state = store.state().unwrap();
    assert_eq!(state.bases.values().count(), 1);
    let base = state.bases.values().next().unwrap();
    assert_eq!((base.space.as_str(), base.name.as_str(), base.active_count()), ("cellar", "Bench", 1));
    assert_eq!(state.dashboards.values().count(), 1);
    let board = state.dashboards.values().next().unwrap();
    assert!(board.space == "cellar" && board.trashed);
}
