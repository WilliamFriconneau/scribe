// SPDX-License-Identifier: AGPL-3.0-only
//! The Connections page as a map: real keys and storages become nodes, planned types never do.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

struct Instance {
    app: axum::Router,
    owner: String,
    member: String,
    _dir: tempfile::TempDir,
}

fn instance() -> Instance {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.create_account("bob", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    store.create_key_full("bob", "Reader key", "memory", None, Some("docs:read")).unwrap();
    store.create_key_full("bob", "Writer key", "memory", None, Some("docs")).unwrap();
    let cookie = |account: &str| format!("arcula_session={}; arcula_csrf=c", store.create_session(account, 3600).unwrap());
    let (owner, member) = (cookie("alice"), cookie("bob"));
    Instance { app: arcula_server::router_at(store, true, path), owner, member, _dir: dir }
}

async fn page(i: &Instance, cookie: &str) -> String {
    let request = Request::get(arcula_server::mem::memory_path("/connexions"))
        .header("cookie", cookie)
        .header("accept-language", "en")
        .body(Body::empty())
        .unwrap();
    let response = i.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    String::from_utf8_lossy(&response.into_body().collect().await.unwrap().to_bytes()).to_string()
}

fn key_id(html: &str, label: &str) -> String {
    // The panel of a key carries its revoke form; find the id from the node of that label.
    let at = html.find(&format!("<strong class=\"n-name\">{label}</strong>")).expect("node of the key");
    let before = &html[..at];
    let start = before.rfind("data-node=\"key-").unwrap() + "data-node=\"key-".len();
    html[start..start + before[start..].find('"').unwrap()].to_string()
}

#[tokio::test]
async fn two_keys_make_two_client_nodes_and_the_storage_a_source_node() {
    let i = instance();
    let html = page(&i, &i.member).await;
    assert_eq!(html.matches("class=\"node\"").count(), 3, "two keys and the storage");
    assert_eq!(html.matches("data-side=\"clients\"").count(), 2);
    assert_eq!(html.matches("data-side=\"sources\"").count(), 1);
    assert!(html.contains("Reader key") && html.contains("Writer key"));
    assert!(html.contains("data-status=\"idle\""), "a key never used is idle");
    assert!(html.contains("data-status=\"connected\""), "the readable memory is connected");
    // Both add buttons, and the plain list for screen readers.
    assert!(html.contains("data-open=\"ajouter-source\"") && html.contains("data-open=\"ajouter-client\""));
    assert!(html.contains("<table class=\"cards-table\">") && html.matches("data-node-open=").count() == 3);
    // The existing flows stay behind the chooser: the key window and one assistant window.
    assert!(html.contains("id=\"nouvelle-cle\"") && html.contains("id=\"connecter-claude\""));
    assert!(html.contains("data-open=\"nouvelle-cle\""));
}

#[tokio::test]
async fn planned_types_are_disabled_entries_and_never_nodes() {
    let i = instance();
    let html = page(&i, &i.owner).await;
    assert_eq!(html.matches("disabled data-planned=").count(), 4);
    for ticket in ["264", "265", "268", "270"] {
        assert!(html.contains(&format!("issues/{ticket}\"")), "#{ticket}");
    }
    assert!(!html.contains("data-node=\"planned") && !html.contains("data-node=\"provider"), "no provider exists, so no node");
}

#[tokio::test]
async fn instance_connections_are_for_the_owner_only() {
    let i = instance();
    let owner = page(&i, &i.owner).await;
    let member = page(&i, &i.member).await;
    assert!(owner.contains("href=\"/providers\"") && owner.contains("href=\"/storage\""));
    assert!(!member.contains("href=\"/providers\"") && member.contains("Instance owner only"));
}

#[tokio::test]
async fn a_revoked_key_stays_on_the_map_as_revoked_and_keeps_no_action() {
    let i = instance();
    let html = page(&i, &i.member).await;
    let id = key_id(&html, "Writer key");
    assert!(html.contains(&format!("id=\"panel-key-{id}\"")) && html.contains("Revoke the key"));
    let request = Request::post("/account/keys/revoke")
        .header("cookie", &i.member)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(format!("csrf=c&key_id={id}")))
        .unwrap();
    assert!(i.app.clone().oneshot(request).await.unwrap().status().is_redirection());
    let after = page(&i, &i.member).await;
    let node = after.find(&format!("data-node=\"key-{id}\"")).unwrap();
    assert!(after[node..node + 200].contains("data-status=\"revoked\""));
    let panel = after.find(&format!("id=\"panel-key-{id}\"")).unwrap();
    let end = after[panel..].find("</section>").unwrap();
    assert!(!after[panel..panel + end].contains("/account/keys/revoke"), "nothing left to revoke");
    // The other key is untouched.
    let reader = key_id(&after, "Reader key");
    assert!(after.contains(&format!("action=\"/account/keys/revoke\"><input type=\"hidden\" name=\"key_id\" value=\"{reader}\"")));
}
