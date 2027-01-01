// SPDX-License-Identifier: AGPL-3.0-only
//! Single "Validate the proposed setup" page: flat, accepted once, creates nothing.
#[path = "common/scratch.rs"]
mod scratch;
use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

struct Fixture {
    dir: std::path::PathBuf,
    app: axum::Router,
    cookie: String,
}

fn fixture() -> Fixture {
    let (dir, guard) = scratch::scratch();
    let path = dir.join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let cookie = format!("arcula_session={}; arcula_csrf=c", store.create_session("alice", 3600).unwrap());
    let app = scratch::keep(arcula_server::router_at(store, false, path), guard)
        .layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))));
    Fixture { dir, app, cookie }
}

impl Fixture {
    async fn get(&self, uri: &str) -> (u16, Option<String>, String) {
        let r = self.app.clone().oneshot(Request::get(arcula_server::mem::memory_path(uri)).header("cookie", &self.cookie).body(Body::empty()).unwrap()).await.unwrap();
        out(r).await
    }
    async fn post(&self, form: &str) -> (u16, Option<String>, String) {
        let r = self
            .app
            .clone()
            .oneshot(
                Request::post("/app/validate")
                    .header("cookie", &self.cookie)
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(form.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        out(r).await
    }
    fn setting(&self, key: &str) -> Option<String> {
        arcula_core::Store::open(self.dir.join("arcula.db")).unwrap().setting(key).unwrap()
    }
}

async fn out(r: axum::response::Response) -> (u16, Option<String>, String) {
    let status = r.status().as_u16();
    let location = r.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_string);
    (status, location, String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap())
}

#[tokio::test]
async fn the_page_is_one_flat_window_with_a_single_button_and_no_choice() {
    let f = fixture();
    for uri in ["/app/validate", "/app/validate?adjust=1"] {
        let (status, _, html) = f.get(uri).await;
        assert_eq!(status, 200, "{html}");
        assert!(html.contains("Validate the proposed setup") && html.contains(">Validate<"), "{html}");
        let main = html[html.find("<main").unwrap_or(0)..].to_lowercase();
        for absent in ["<details", "<summary", "checkbox", "radio", "adjust", "health", "apple", "symptom"] {
            assert!(!main.contains(absent), "{absent} in {main}");
        }
    }
}

#[tokio::test]
async fn validate_is_accepted_once_then_goes_to_the_app_and_creates_nothing() {
    let f = fixture();
    let (status, location, _) = f.post("csrf=c").await;
    assert_eq!((status, location.as_deref()), (303, Some("/app")));
    assert_eq!(f.setting("setup:alice").as_deref(), Some(r#"{"validated":true}"#));
    assert!(f.setting("vaults:alice").is_none());
    let (status, location, _) = f.get("/app/validate").await;
    assert_eq!((status, location.as_deref()), (303, Some("/app")), "already validated: no more window");
}

#[tokio::test]
async fn a_bad_csrf_changes_nothing() {
    let f = fixture();
    let (status, _, _) = f.post("csrf=nope").await;
    assert_eq!(status, 403);
    assert!(f.setting("setup:alice").is_none());
}

#[tokio::test]
async fn validating_leaves_vaults_and_earlier_settings_as_they_are() {
    let f = fixture();
    let store = arcula_core::Store::open(f.dir.join("arcula.db")).unwrap();
    let vaults = r#"[{"space":"maison"},{"space":"health"}]"#;
    store.set_setting("vaults:alice", vaults).unwrap();
    store.set_setting("setup:alice", r#"{"validated":false,"health_vault":true,"apple_health":"local"}"#).unwrap();
    drop(store);
    // A page opened before this version still posts its choices: they are ignored.
    let (status, _, _) = f.post("csrf=c&health_vault=1&apple_health=arcula").await;
    assert_eq!(status, 303);
    assert_eq!(f.setting("vaults:alice").as_deref(), Some(vaults));
    let saved: serde_json::Value = serde_json::from_str(&f.setting("setup:alice").unwrap()).unwrap();
    assert_eq!(saved, serde_json::json!({ "validated": true, "health_vault": true, "apple_health": "local" }));
}

#[tokio::test]
async fn an_account_validated_earlier_goes_straight_to_the_app() {
    let f = fixture();
    arcula_core::Store::open(f.dir.join("arcula.db"))
        .unwrap()
        .set_setting("setup:alice", r#"{"validated":true,"health_vault":true,"daily_health":true,"symptom_frequency":true,"apple_health":"arcula"}"#)
        .unwrap();
    let (status, location, _) = f.get("/app/validate").await;
    assert_eq!((status, location.as_deref()), (303, Some("/app")));
}
