// SPDX-License-Identifier: AGPL-3.0-only
//! The memory interface under `/mem`: previous page paths redirect, other endpoints keep their
//! paths, `/` leads to the memory interface while the bots workspace is off. Invented data.

use std::net::SocketAddr;

use arcula_core::Store;
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Method, Request};
use http_body_util::BodyExt;
use tower::ServiceExt;

struct Rig {
    _dir: tempfile::TempDir,
    app: axum::Router,
    session: String,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = store.create_session("alice", 3600).unwrap();
    let app = arcula_server::router_at(store, false, path)
        .layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))));
    Rig { _dir: dir, app, session }
}

async fn call(app: &axum::Router, method: Method, uri: &str, cookie: Option<&str>) -> (u16, Option<String>, String) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    let response = app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let location = response.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_string);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, location, String::from_utf8_lossy(&bytes).to_string())
}

/// Every page route of the previous layout, with a concrete value for each parameter.
const OLD_PAGES: &[&str] = &[
    "/aide", "/account", "/account/2fa", "/account/devices", "/admin", "/app", "/app/new", "/app/validate",
    "/app/search", "/app/bases", "/app/dashboards", "/app/space/garden", "/app/note/garden/n1",
    "/app/thumb/abc", "/app/base/garden/b1", "/app/base/garden/b1/grille", "/app/base/garden/b1/export.csv",
    "/app/dashboard/garden/d1", "/app/dashboard/garden/d1/carte/c1", "/app/page/garden/p1",
    "/app/page/garden/p1/contenu", "/app/explorer", "/app/explorer/garden", "/app/explorer/garden/fichiers",
    "/app/explorer/garden/corbeille", "/app/explorer/garden/carte", "/app/explorer/garden/carte/donnees",
    "/app/explorer/garden/suivi", "/app/files", "/app/files/garden", "/app/files/garden/depot",
    "/app/files/garden/telecharger", "/app/files/garden/rapport", "/apps/seance", "/apps/seance/",
    "/brancher", "/brancher/autorisation.png", "/brancher/acces.png", "/connexions", "/import", "/janitor",
    "/join", "/journal", "/login/key", "/login/recovery", "/providers", "/regles", "/set-password",
    "/settings", "/setup", "/storage", "/storage/recovery", "/unlock", "/users", "/voice",
];

/// Endpoints and assets that must keep answering where they are.
const UNMOVED: &[(&str, &str)] = &[
    ("GET", "/healthz"),
    ("GET", "/mcp/info"),
    ("GET", "/.well-known/oauth-authorization-server"),
    ("GET", "/.well-known/oauth-protected-resource"),
    ("GET", "/authorize"),
    ("GET", "/logo.svg"),
    ("GET", "/favicon-32.png"),
    ("GET", "/font/geist.woff2"),
    ("GET", "/voice/tasks"),
    ("GET", "/v1/models"),
    ("POST", "/mcp"),
    ("POST", "/token"),
    ("POST", "/register"),
    ("POST", "/revoke"),
    ("POST", "/login"),
    ("POST", "/logout"),
    ("POST", "/onboarding"),
];

#[tokio::test]
async fn every_previous_page_path_redirects_permanently_to_mem() {
    let rig = rig();
    for old in OLD_PAGES {
        for method in [Method::GET, Method::HEAD] {
            let (status, location, _) = call(&rig.app, method.clone(), old, None).await;
            assert_eq!(status, 308, "{method} {old}");
            assert_eq!(location.as_deref(), Some(format!("/mem{old}").as_str()), "{method} {old}");
        }
        // The query string travels with the redirect.
        let (status, location, _) = call(&rig.app, Method::GET, &format!("{old}?q=a%20b&x=1"), None).await;
        assert_eq!(status, 308, "{old}");
        assert_eq!(location, Some(format!("/mem{old}?q=a%20b&x=1")), "{old}");
    }
}

#[tokio::test]
async fn redirected_paths_resolve_to_a_page_not_to_a_loop() {
    let rig = rig();
    let cookie = format!("arcula_session={}; arcula_csrf=t", rig.session);
    for old in ["/app", "/aide", "/account", "/app/bases", "/app/search?q=x", "/journal", "/connexions", "/voice"] {
        let (status, location, _) = call(&rig.app, Method::GET, old, Some(&cookie)).await;
        assert_eq!(status, 308, "{old}");
        let target = location.unwrap();
        let (status, location, body) = call(&rig.app, Method::GET, &target, Some(&cookie)).await;
        assert_eq!(status, 200, "{target}: {location:?} {body}");
    }
}

#[tokio::test]
async fn endpoints_that_are_not_pages_keep_their_paths() {
    let rig = rig();
    for (method, path) in UNMOVED {
        let method: Method = method.parse().unwrap();
        let (status, location, _) = call(&rig.app, method.clone(), path, None).await;
        assert!(
            !location.as_deref().is_some_and(|l| l.starts_with("/mem")),
            "{method} {path} was moved: {status} {location:?}"
        );
        assert_ne!(status, 404, "{method} {path}");
        assert_ne!(status, 308, "{method} {path}");
    }
}

#[tokio::test]
async fn a_form_post_to_a_previous_path_is_not_redirected() {
    let rig = rig();
    // No CSRF token: the handler refuses it itself, which proves it was reached.
    let (status, location, _) = call(&rig.app, Method::POST, "/app/new", Some(&format!("arcula_session={}", rig.session))).await;
    assert_ne!(status, 308);
    assert_ne!(status, 404);
    assert!(location.is_none_or(|l| !l.starts_with("/mem")));
}

#[tokio::test]
async fn the_root_goes_to_the_memory_interface_while_the_workspace_is_off() {
    let rig = rig();
    let (status, location, _) = call(&rig.app, Method::GET, "/", None).await;
    assert_eq!((status, location.as_deref()), (307, Some("/mem")));
    let (status, location, _) = call(&rig.app, Method::GET, "/?next=%2Fapp%2Fbases", None).await;
    assert_eq!((status, location.as_deref()), (307, Some("/mem?next=%2Fapp%2Fbases")));
    // No bots route exists.
    for path in ["/api/bots/v1/tree", "/app.css", "/sw.js", "/manifest.webmanifest"] {
        let (status, _, _) = call(&rig.app, Method::GET, path, None).await;
        assert_eq!(status, 404, "{path}");
    }
}

#[tokio::test]
async fn mem_is_the_sign_in_page_and_sends_a_signed_in_person_on() {
    let rig = rig();
    let (status, _, body) = call(&rig.app, Method::GET, "/mem", None).await;
    assert_eq!(status, 200);
    assert!(body.contains("<title>Connexion"), "{body}");
    let cookie = format!("arcula_session={}", rig.session);
    let (status, location, _) = call(&rig.app, Method::GET, "/mem", Some(&cookie)).await;
    assert_eq!(status, 303);
    assert_eq!(location.as_deref(), Some("/app"));
    let (status, location, _) = call(&rig.app, Method::GET, "/mem?next=%2Fapp%2Fbases", Some(&cookie)).await;
    assert_eq!((status, location.as_deref()), (303, Some("/app/bases")));
}

#[tokio::test]
async fn a_page_without_a_session_sends_to_the_sign_in_page_with_the_way_back() {
    let rig = rig();
    let (status, location, _) = call(&rig.app, Method::GET, "/mem/app/bases", None).await;
    assert_eq!(status, 303);
    assert_eq!(location.as_deref(), Some("/mem?next=%2Fmem%2Fapp%2Fbases"));
}

#[tokio::test]
async fn navigation_of_the_memory_interface_points_at_mem_pages() {
    let rig = rig();
    let cookie = format!("arcula_session={}; arcula_csrf=t", rig.session);
    let (status, _, body) = call(&rig.app, Method::GET, "/mem/app", Some(&cookie)).await;
    assert_eq!(status, 200);
    assert!(body.contains(r#"href="/mem/app/bases""#), "{body}");
    assert!(body.contains(r#"action="/mem/app/search""#));
    assert!(!body.contains(r#"class="home-link""#), "the workspace is off, no Home link");
    assert!(body.contains(r#"action="/logout""#));
}
