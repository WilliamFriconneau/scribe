// SPDX-License-Identifier: AGPL-3.0-only
//! Public address: the first address of ARCULA_PUBLIC_URL is the one shown and
//! copied everywhere; a human page opened on another listed address goes back
//! to the first; machine endpoints keep answering on the old address.
//! One test binary on purpose: the public address list is read from the process.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

const PRIMARY: &str = "https://scribe.exemple.test";
const OLD: &str = "https://arcula.exemple.test";

fn use_both_addresses() {
    std::env::set_var("ARCULA_PUBLIC_URL", format!("{PRIMARY},{OLD}"));
}

async fn read(response: axum::response::Response) -> (StatusCode, axum::http::HeaderMap, String) {
    let (parts, body) = response.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    (parts.status, parts.headers, String::from_utf8_lossy(&bytes).into_owned())
}

fn fixture() -> (axum::Router, String, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let session = store.create_session("alice", 3600).unwrap();
    let (key, _) = store.create_key_full("alice", "test", "admin", None, None).unwrap();
    let cookie = format!("arcula_session={session}; arcula_csrf=csrf1");
    (arcula_server::router_at(store, true, path), key, cookie, dir)
}

async fn get(app: &axum::Router, path: &str, host: &str, headers: &[(&str, &str)]) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut builder = Request::get(arcula_server::mem::memory_path(path)).header("host", host);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    read(app.clone().oneshot(builder.body(Body::empty()).unwrap()).await.unwrap()).await
}

#[tokio::test]
async fn first_address_is_the_one_shown_and_copied() {
    use_both_addresses();
    let (app, _key, cookie, _dir) = fixture();

    // A human page opened on the old address goes to the same page, query included.
    let (status, headers, _) = get(&app, "/brancher?x=1", "arcula.exemple.test", &[]).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers.get("location").unwrap(), &format!("{PRIMARY}/mem/brancher?x=1"));
    let (status, headers, _) = get(&app, "/?next=%2Fapp", "arcula.exemple.test", &[]).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers.get("location").unwrap(), &format!("{PRIMARY}/?next=%2Fapp"));

    // The guide, in both languages, shows and copies only the first address.
    for lang in ["fr", "en"] {
        let (status, _, body) = get(&app, "/brancher", "scribe.exemple.test", &[("accept-language", lang)]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(&format!("{PRIMARY}/mcp")), "{lang}: {body}");
        assert!(!body.contains("arcula.exemple.test"), "{lang}: {body}");
    }

    // The settings page, the connections page and the invitation copy the first address.
    let (status, _, body) = get(&app, "/settings", "scribe.exemple.test", &[("cookie", &cookie)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(&format!("<code>{PRIMARY}</code>")), "{body}");
    assert!(body.contains(&format!("<pre data-copy>{PRIMARY}/mcp</pre>")), "{body}");
    assert!(!body.contains("arcula.exemple.test"), "{body}");
    let (status, _, body) = get(&app, "/connexions", "scribe.exemple.test", &[("cookie", &cookie)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.contains("arcula.exemple.test"), "{body}");
    let invite = app.clone().oneshot(
        Request::post(format!("/users/{}", "invite"))
            .header("host", "scribe.exemple.test")
            .header("cookie", &cookie)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("csrf=csrf1"))
            .unwrap()
    ).await.unwrap();
    let (status, _, body) = read(invite).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(&format!("{PRIMARY}/join?token=")), "{body}");
    assert!(!body.contains("arcula.exemple.test"), "{body}");

    // A new key carries the first address in its text, even when created from the old host.
    let created = app.clone().oneshot(
        Request::post("/account/keys")
            .header("host", "arcula.exemple.test")
            .header("cookie", &cookie)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("csrf=csrf1&name=test&access=all&rights=rw&expiry=never"))
            .unwrap()
    ).await.unwrap();
    let (status, headers, body) = read(created).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(headers.get("location").is_none());
    assert!(body.contains(&format!("Instance : {PRIMARY}")), "{body}");
    assert!(!body.contains("arcula.exemple.test"), "{body}");
}

#[tokio::test]
async fn assistant_endpoints_answer_on_the_old_address_without_redirect() {
    use_both_addresses();
    let (app, key, _cookie, _dir) = fixture();
    let old = "arcula.exemple.test";

    for path in ["/.well-known/oauth-authorization-server", "/.well-known/oauth-protected-resource", "/mcp", "/mcp/info", "/healthz"] {
        let (status, headers, _) = get(&app, path, old, &[]).await;
        assert!(headers.get("location").is_none(), "{path} must not redirect");
        assert!(
            !matches!(status, StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER | StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT),
            "{path}: {status}"
        );
    }
    let (status, _, body) = get(&app, "/.well-known/oauth-authorization-server", old, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"issuer\":\"https://arcula.exemple.test\""), "{body}");
    let (status, headers, _) = get(&app, "/mcp", old, &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let auth = headers.get("www-authenticate").unwrap().to_str().unwrap();
    assert!(auth.contains("https://arcula.exemple.test/.well-known/oauth-protected-resource"), "{auth}");

    // An assistant already connected with an API key still answers on the old address.
    let call = app.clone().oneshot(
        Request::post("/mcp")
            .header("host", old)
            .header("authorization", format!("Bearer {key}"))
            .header("content-type", "application/json")
            .body(Body::from(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#))
            .unwrap()
    ).await.unwrap();
    let (status, headers, body) = read(call).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(headers.get("location").is_none());
    assert!(body.contains("\"title\":\"Loculus Scribe\""), "{body}");

    // Deposits and keys: audio task list, transcription models, OAuth registration.
    let tasks = app.clone().oneshot(
        Request::get(arcula_server::mem::memory_path("/voice/tasks"))
            .header("host", old)
            .header("authorization", format!("Bearer {key}"))
            .body(Body::empty())
            .unwrap()
    ).await.unwrap();
    let (status, headers, body) = read(tasks).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(headers.get("location").is_none());
    let models = app.clone().oneshot(
        Request::get(arcula_server::mem::memory_path("/v1/models"))
            .header("host", old)
            .header("authorization", format!("Bearer {key}"))
            .body(Body::empty())
            .unwrap()
    ).await.unwrap();
    let (status, headers, _) = read(models).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get("location").is_none());
    let register = app.clone().oneshot(
        Request::post("/register")
            .header("host", old)
            .header("content-type", "application/json")
            .body(Body::from(r#"{"client_name":"Assistant","redirect_uris":["http://127.0.0.1:9/callback"]}"#))
            .unwrap()
    ).await.unwrap();
    let (status, headers, body) = read(register).await;
    assert!(status.is_success(), "{status} {body}");
    assert!(headers.get("location").is_none());
    assert!(body.contains("client_id"), "{body}");
}
