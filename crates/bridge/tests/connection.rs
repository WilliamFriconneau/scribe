// SPDX-License-Identifier: AGPL-3.0-only
//! The two ways in, against the server's own pages: the browser's part is
//! played here, form by form, as a person would click.

use std::net::SocketAddr;

use arcula_core::Store;
use bridge::connection::{self, Access, Failure};
use bridge::{Config, Outbox};
use serde_json::json;

const RETURN_URL: &str = "dev.scribe.loculus-scribe:/connexion";
const NOW: i64 = 1_800_000_000;

fn serve(router: axum::Router) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async move {
            listener.set_nonblocking(true).unwrap();
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, router).await.unwrap();
        });
    });
    format!("http://127.0.0.1:{port}")
}

/// A Scribe server with one account and its password.
fn server() -> (tempfile::TempDir, arcula_server::App, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let key = store.create_key("alice", None).unwrap();
    let hash = arcula_server::site::hash_password("correct-horse").unwrap();
    store.set_password("alice", &hash).unwrap();
    let app = arcula_server::app_at(store, false, path);
    let base = serve(arcula_server::router_with_app(app.clone()).layer(axum::Extension(
        axum::extract::connect_info::ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))),
    )));
    (dir, app, base, key)
}

/// The person in their browser: they sign in, then answer the consent page.
/// Returns the address the browser is sent back to.
fn browser(url: &str, response: &[(&str, &str)]) -> String {
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder().max_redirects(0).build(),
    );
    let url = url::Url::parse(url).unwrap();
    let base = url.origin().ascii_serialization();
    let request: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let cookie = |response: &ureq::http::Response<ureq::Body>, name: &str| {
        response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok()?.split(';').next()?.split_once('='))
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.to_string())
    };
    let send = |path: &str, cookies: &str, fields: &[(&str, &str)]| {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&request)
            .extend_pairs(fields)
            .finish();
        agent
            .post(format!("{base}{path}"))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Cookie", cookies)
            .send(body.as_bytes())
            .unwrap()
    };
    let page = agent.get(url.as_str()).call().unwrap();
    let csrf = cookie(&page, "arcula_csrf").unwrap();
    let page = send(
        "/authorize",
        &format!("arcula_csrf={csrf}"),
        &[("_csrf", &csrf), ("account", "alice"), ("password", "correct-horse"), ("code", "")],
    );
    let session = cookie(&page, "arcula_session").unwrap();
    let csrf = cookie(&page, "arcula_csrf").unwrap();
    let mut fields = vec![("_csrf", csrf.as_str())];
    fields.extend_from_slice(response);
    send(
        "/authorize/consent",
        &format!("arcula_session={session}; arcula_csrf={csrf}"),
        &fields,
    )
    .headers()["location"]
        .to_str()
        .unwrap()
        .to_string()
}

const YES: [(&str, &str); 2] = [("decision", "allow"), ("scope_deposit", "yes")];

fn signed_in(base: &str) -> Access {
    let request = connection::start(base, RETURN_URL).unwrap();
    connection::finish(&request, &browser(&request.url, &YES), NOW).unwrap()
}

#[test]
fn browser_opens_access_and_an_audio_leaves() {
    let (_dir, app, base, _) = server();
    let access = signed_in(&base);
    assert!(access.bearer.starts_with("aro_"));
    assert_eq!(access.expires_at, NOW + 3600);

    let dirs = tempfile::tempdir().unwrap();
    let config = Config {
        server: access.server.clone(),
        key: access.bearer.clone(),
        outbox: dirs.path().join("outbox"),
    };
    let audio = dirs.path().join("reunion.wav");
    std::fs::write(&audio, b"RIFF un audio").unwrap();
    config.keep_audio(&audio, "Réunion", NOW).unwrap();
    assert_eq!(config.flush(NOW).unwrap(), 0);
    assert_eq!(app.store.read().voice_tasks("alice").unwrap().len(), 1);
}

#[test]
fn a_deny_is_a_deny() {
    let (_dir, _app, base, _) = server();
    let request = connection::start(&base, RETURN_URL).unwrap();
    let reply = browser(&request.url, &[("decision", "deny")]);
    assert_eq!(connection::finish(&request, &reply, NOW), Err(Failure::Denied));
}

#[test]
fn access_without_deposit_right_is_not_kept() {
    let (_dir, app, base, _) = server();
    let request = connection::start(&base, RETURN_URL).unwrap();
    // The consent page only hands back the rights the application asked for, so the narrow code
    // is made here instead: an older server, or one that goes wrong, can still answer with a
    // grant that does not carry the one right this app lives on.
    let page = url::Url::parse(&request.url).unwrap();
    let param = |name: &str| {
        page.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
            .unwrap()
    };
    let code = app
        .store
        .lock()
        .unwrap()
        .oauth_create_code(&param("client_id"), "alice", RETURN_URL, "read", &param("code_challenge"), 60)
        .unwrap();
    let reply = format!("{RETURN_URL}?code={code}&state={}", param("state"));
    assert_eq!(connection::finish(&request, &reply, NOW), Err(Failure::NoDeposit));
}

#[test]
fn response_to_another_request_is_refused() {
    let (_dir, _app, base, _) = server();
    let one = connection::start(&base, RETURN_URL).unwrap();
    let other = connection::start(&base, RETURN_URL).unwrap();
    let reply = browser(&one.url, &YES);
    assert_eq!(connection::finish(&other, &reply, NOW), Err(Failure::Mismatch));
    // The code is still good for the one that asked, and only once.
    assert!(connection::finish(&one, &reply, NOW).is_ok());
    assert_eq!(connection::finish(&one, &reply, NOW), Err(Failure::Mismatch));
}

#[test]
fn access_renews_before_expiring() {
    let (_dir, _app, base, _) = server();
    let access = signed_in(&base);
    assert_eq!(connection::renew(&access, false, NOW + 60), Ok(None));
    let fresh = connection::renew(&access, false, NOW + 3000).unwrap().unwrap();
    assert_ne!(fresh.bearer, access.bearer);
    assert_eq!(fresh.expires_at, NOW + 3000 + 3600);
    let forced = connection::renew(&fresh, true, NOW + 3001).unwrap().unwrap();
    assert_ne!(forced.bearer, fresh.bearer);
}

#[test]
fn signing_out_ends_access_on_the_server() {
    let (_dir, _app, base, _) = server();
    let access = signed_in(&base);
    connection::revoke(&access);
    assert_eq!(connection::renew(&access, true, NOW), Err(Failure::Ended));
    assert_eq!(connection::with_key(&base, &access.bearer), Err(Failure::Key));
}

#[test]
fn server_says_which_account_it_is() {
    let (_dir, _app, base, key) = server();
    let access = signed_in(&base);
    assert_eq!(connection::account(&access).as_deref(), Ok("alice"));
    let key = connection::with_key(&base, &key).unwrap();
    assert_eq!(connection::account(&key).as_deref(), Ok("alice"));
    connection::revoke(&access);
    assert_eq!(connection::account(&access), Err(Failure::Key));
    let far = Access { server: "http://127.0.0.1:1".into(), ..key.clone() };
    assert_eq!(connection::account(&far), Err(Failure::Unreachable));
    let site = serve(axum::Router::new().fallback(|| async { "<html>" }));
    assert_eq!(connection::account(&Access { server: site, ..key }), Err(Failure::NotScribe));
}

#[test]
fn access_follows_service_to_its_new_address() {
    let old = Access {
        server: "https://arcula.loculus.dev".into(),
        bearer: "aro_a".into(),
        client_id: Some("c".into()),
        refresh: Some("r".into()),
        expires_at: NOW,
    };
    let fresh = connection::moved(&old).unwrap();
    assert_eq!(fresh, Access { server: "https://scribe.loculus.dev".into(), ..old });
    // Once there, or anywhere else, it stays.
    assert_eq!(connection::moved(&fresh), None);
    let elsewhere = Access { server: "https://scribe.example.net".into(), ..fresh };
    assert_eq!(connection::moved(&elsewhere), None);
}

#[test]
fn only_the_servers_word_ends_an_access() {
    let access = |server: String| Access {
        server,
        bearer: "a".into(),
        client_id: Some("c".into()),
        refresh: Some("r".into()),
        expires_at: 0,
    };
    assert_eq!(
        connection::renew(&access("http://127.0.0.1:1".into()), false, NOW),
        Err(Failure::Unreachable)
    );
    // A proxy with a page of its own, or a server that restarts.
    for status in [400u16, 404, 503] {
        let base = serve(axum::Router::new().fallback(move || async move {
            (axum::http::StatusCode::from_u16(status).unwrap(), "<html>")
        }));
        assert_eq!(connection::renew(&access(base), false, NOW), Err(Failure::Server));
    }
}

#[test]
fn key_says_what_is_wrong() {
    let (_dir, _app, base, key) = server();
    let access = connection::with_key(&format!(" {base}/ "), &format!("{key}\n")).unwrap();
    assert_eq!(access.server, base);
    assert_eq!(access.bearer, key);
    assert_eq!(connection::renew(&access, false, NOW), Ok(None));
    assert_eq!(connection::with_key(&base, "mauvaise"), Err(Failure::Key));
    assert_eq!(connection::with_key("http://127.0.0.1:1", "k"), Err(Failure::Unreachable));
    assert_eq!(connection::with_key("http://scribe.example.net", "k"), Err(Failure::Address));
    assert_eq!(connection::with_key("", "k"), Err(Failure::Address));

    let dictation = serve(axum::Router::new().fallback(|| async {
        (
            axum::http::StatusCode::FORBIDDEN,
            axum::Json(json!({ "error": { "code": "dictation_only", "message": "x" } })),
        )
    }));
    assert_eq!(connection::with_key(&dictation, "lv_x"), Err(Failure::DictationOnly));

    // A site that is not a Scribe server, whether it says 200 or 404.
    for status in [200u16, 404] {
        let site = serve(axum::Router::new().fallback(move || async move {
            (axum::http::StatusCode::from_u16(status).unwrap(), "<html>")
        }));
        assert_eq!(connection::with_key(&site, "k"), Err(Failure::NotScribe));
        assert_eq!(connection::start(&site, RETURN_URL).err(), Some(Failure::NotScribe));
    }
}

#[test]
fn each_audio_says_where_it_stands() {
    let (_dir, app, base, key) = server();
    let dirs = tempfile::tempdir().unwrap();
    let config = Config { server: base, key: key.clone(), outbox: dirs.path().join("outbox") };
    let outbox = Outbox::open(&config.outbox).unwrap();
    let keep = |title: &str, when: i64| {
        let audio = dirs.path().join("a.wav");
        std::fs::write(&audio, b"RIFF un audio").unwrap();
        config.keep_audio(&audio, title, when).unwrap();
    };
    keep("Une", NOW);
    keep("Deux", NOW + 1);
    keep("Trois", NOW + 2);
    let states = || -> Vec<(String, &'static str, String)> {
        bridge::items(&outbox).into_iter().map(|i| (i.title, i.state, i.reason)).collect()
    };
    assert_eq!(states()[0], ("Trois".into(), "waiting", String::new()));

    // A wrong key is said at the first refusal, not at the fifth.
    let wrong = Config { server: config.server.clone(), key: "x".into(), outbox: config.outbox.clone() };
    wrong.flush(NOW).unwrap();
    assert_eq!(states()[2], ("Une".into(), "refused", "unauthorized".into()));

    assert_eq!(config.flush(NOW + 3).unwrap(), 0);
    assert_eq!(states()[1], ("Deux".into(), "transcribing", String::new()));
    assert_eq!(config.follow().unwrap(), 3, "the server still works on them");

    let task = |title: &str| {
        outbox.sent().into_iter().find(|e| e.title == title).unwrap().task_id.unwrap()
    };
    {
        let store = app.store.lock().unwrap();
        store.voice_task_set_status(&task("Une"), "done", None, Some("n1")).unwrap();
        store
            .voice_task_set_status(&task("Deux"), "error", Some("aucune parole détectée"), None)
            .unwrap();
        store
            .voice_task_set_status(&task("Trois"), "error", Some("moteur absent"), None)
            .unwrap();
    }
    assert_eq!(config.follow().unwrap(), 0);
    assert_eq!(
        states(),
        [
            ("Trois".into(), "failed", "engine".into()),
            ("Deux".into(), "failed", "no_speech".into()),
            ("Une".into(), "ready", String::new()),
        ]
    );
    let items = bridge::items(&outbox);
    assert_eq!(items[0].detail, "moteur absent");
    assert_eq!(items[2].note.as_deref(), Some("journal/n1"));

    // Leaving the server: what it took is its own, what waits stays.
    keep("Quatre", NOW + 4);
    outbox.leave().unwrap();
    assert_eq!(states(), [("Quatre".into(), "waiting", String::new())]);
    assert_eq!(config.flush(NOW + 5).unwrap(), 0);
}
