// SPDX-License-Identifier: AGPL-3.0-only
//! Transcription settings through the web page.
//!
//! The thread count is chosen by the local engine at startup: the page
//! no longer offers it, and saving it does not touch the stored value.
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

struct Fixture {
    app: axum::Router,
    cookie: String,
    path: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let cookie = format!(
        "arcula_session={}; arcula_csrf=c",
        store.create_session("alice", 3600).unwrap()
    );
    let app = arcula_server::router_at(store, false, path.clone())
        .layer(axum::Extension(ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4242,
        )))));
    Fixture { app, cookie, path, _dir: dir }
}

async fn get(app: &axum::Router, cookie: &str, uri: &str) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(
            Request::get(arcula_server::mem::memory_path(uri))
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn post(app: &axum::Router, cookie: &str, uri: &str, body: String) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(
            Request::post(uri)
                .header("cookie", cookie)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

/// A setting saved by the page is read back by the page and by the database.
#[tokio::test]
async fn settings_are_saved_then_read_back() {
    let f = fixture();
    let (status, _) = post(
        &f.app,
        &f.cookie,
        "/voice/settings/web",
        "csrf=c&engine=local&remote_base=&model=&language=en&vocabulary=Reunion,ordre+du+jour&keep_audio=1"
            .to_string(),
    )
    .await;
    assert!(status.is_redirection(), "save not redirected: {status}");

    let (status, body) = get(&f.app, &f.cookie, "/voice").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("name=\"language\" value=\"en\""),
        "the saved language is not read back"
    );
    assert!(
        body.contains("name=\"keep_audio\" value=\"1\" checked"),
        "the keep audio box is not read back checked"
    );
    assert!(!body.contains("name=\"threads\""), "setting with no effect still offered");

    let store = arcula_core::Store::open(&f.path).unwrap();
    let saved = store.voice_settings("alice").unwrap();
    assert_eq!(saved.language.as_deref(), Some("en"));
    assert!(saved.keep_audio);
    assert_eq!(saved.threads, 4);
    assert_eq!(saved.vocabulary.as_deref(), Some("Reunion,ordre du jour"));
}

/// The page creates a key limited to dictation by default, says each key's
/// right in the browser language, and changes it with a button.
#[tokio::test]
async fn key_right_is_chosen_shown_and_changed_by_the_page() {
    let f = fixture();
    let (status, body) = post(&f.app, &f.cookie, "/voice/keys/web", "csrf=c&name=clavier&days=".into()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("elle ne fait rien d'autre"), "{body}");
    assert!(body.contains("Afficher le QR code"), "{body}");
    assert!(body.contains("id=\"connection-qr\" class=\"qr-panel\" hidden"), "{body}");
    assert!(body.contains("<svg"), "{body}");
    assert!(!body.contains("scribe://connect"), "the QR payload stays inside the QR code");
    let (_, body) = post(&f.app, &f.cookie, "/voice/keys/web", "csrf=c&name=ordinateur&days=&deposit=1".into()).await;
    assert!(body.contains("peut déposer des notes"), "{body}");

    let store = arcula_core::Store::open(&f.path).unwrap();
    let rights = || {
        let mut keys = store.voice_keys_list("alice").unwrap();
        keys.reverse();
        keys.into_iter().map(|key| (key.id, key.deposit)).collect::<Vec<_>>()
    };
    let (first, second) = (rights()[0].0, rights()[1].0);
    assert_eq!(rights(), [(first, false), (second, true)]);

    let (_, body) = get(&f.app, &f.cookie, "/voice").await;
    assert!(body.contains("<strong>clavier</strong><div>Dictée seule</div>"), "{body}");
    assert!(body.contains("<strong>ordinateur</strong><div>Dictée et dépôt de notes</div>"), "{body}");
    assert!(body.contains("Permettre le dépôt de notes") && body.contains("Limiter à la dictée"));
    let response = f.app.clone().oneshot(
        Request::get(arcula_server::mem::memory_path("/voice"))
            .header("cookie", &f.cookie)
            .header("accept-language", "en")
            .body(Body::empty())
            .unwrap(),
    );
    let bytes = response.await.unwrap().into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8_lossy(&bytes);
    assert!(body.contains("<strong>clavier</strong><div>Dictation only</div>"), "{body}");
    assert!(body.contains("Allow note deposit") && !body.contains("Dictée seule"), "{body}");

    for (id, deposit, expected) in [(first, "1", [true, true]), (second, "", [true, false])] {
        let form = format!("csrf=c&id={id}&deposit={deposit}");
        let (status, _) = post(&f.app, &f.cookie, "/voice/keys/deposit/web", form).await;
        assert!(status.is_redirection());
        assert_eq!(rights().iter().map(|key| key.1).collect::<Vec<_>>(), expected);
    }
    // Without a session, nothing changes.
    post(&f.app, "arcula_csrf=c", "/voice/keys/deposit/web", format!("csrf=c&id={first}&deposit=")).await;
    assert!(rights()[0].1);
}

async fn post_from(app: &axum::Router, cookie: &str, uri: &str, body: String, site: &str) -> StatusCode {
    let request = Request::post(uri)
        .header("cookie", cookie)
        .header("sec-fetch-site", site)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap();
    app.clone().oneshot(request).await.unwrap().status()
}

/// The four dictation forms refuse a forged request and accept the page's.
#[tokio::test]
async fn dictation_forms_are_protected_against_forged_requests() {
    let f = fixture();
    let settings = "engine=remote&remote_base=https://exemple.test";
    let (status, _) = post(&f.app, &f.cookie, "/voice/keys/web", "csrf=c&name=clavier&days=".into()).await;
    assert_eq!(status, StatusCode::OK);
    let store = arcula_core::Store::open(&f.path).unwrap();
    let id = store.voice_keys_list("alice").unwrap()[0].id;
    let forged = [
        ("/voice/settings/web", settings.to_string()),
        ("/voice/keys/web", "name=intrus&days=".to_string()),
        ("/voice/keys/deposit/web", format!("id={id}&deposit=1")),
        ("/voice/keys/revoke/web", format!("id={id}")),
    ];
    for (uri, body) in &forged {
        // Without a token, with a fake one, then from a sibling subdomain with the right one.
        for form in [body.clone(), format!("csrf=x&{body}")] {
            let (status, _) = post(&f.app, &f.cookie, uri, form).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        }
        let status = post_from(&f.app, &f.cookie, uri, format!("csrf=c&{body}"), "same-site").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    let keys = store.voice_keys_list("alice").unwrap();
    assert_eq!(keys.len(), 1);
    assert!(!keys[0].deposit && keys[0].revoked_at.is_none());
    assert_ne!(store.voice_settings("alice").unwrap().engine, "remote");

    // The page carries the token in each of its dictation forms, and they pass.
    let (_, page) = get(&f.app, &f.cookie, "/voice").await;
    let forms: Vec<&str> = page.split("<form ").skip(1).filter(|form| form.contains("action=\"/voice/")).collect();
    assert_eq!(forms.len(), 4);
    for form in forms {
        assert!(form.split("</form>").next().unwrap().contains("name=\"csrf\" value=\"c\""), "{form}");
    }
    let status = post_from(&f.app, &f.cookie, "/voice/settings/web", format!("csrf=c&{settings}"), "same-origin").await;
    assert!(status.is_redirection());
    assert_eq!(store.voice_settings("alice").unwrap().engine, "remote");
}
