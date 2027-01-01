// SPDX-License-Identifier: AGPL-3.0-only
//! The right to deposit audio: an OAuth token carries its rights ("read write
//! deposit"), and voice deposits (`/voice/upload/start`) like
//! transcription settings (`/voice/settings`) cannot settle
//! for a valid key: the deposit right is required, whatever the holder
//! (OAuth token, API key, health ingestion key).

use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

struct Fixture {
    app: axum::Router,
    read: String,
    write: String,
    deposit: String,
    key: String,
    /// API key with read-only access to `journal`.
    reads_journal: String,
    /// API key that writes only to `journal`.
    writes_journal: String,
    health: String,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let client = store
        .oauth_add_client("Assistant", &[format!("http://127.0.0.1:9/callback")], None)
        .unwrap();
    let read = store
        .oauth_issue_token(&client, "alice", "read", "access", 3600)
        .unwrap();
    let write = store
        .oauth_issue_token(&client, "alice", "read write", "access", 3600)
        .unwrap();
    let deposit = store
        .oauth_issue_token(&client, "alice", "read deposit", "access", 3600)
        .unwrap();
    let key = store.create_key("alice", Some("assistant")).unwrap();
    let for_space = |scope: &str, spaces: &str| {
        store.create_key_full("alice", "essai", scope, None, Some(spaces)).unwrap().0
    };
    let reads_journal = for_space("memory", "journal:read");
    let writes_journal = for_space("memory", "journal");
    let health = for_space("health", "journal");
    let app = arcula_server::router_at(store, false, path)
        .layer(axum::Extension(ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1], 4242,
        )))));
    Fixture { app, read, write, deposit, key, reads_journal, writes_journal, health, _dir: dir }
}

async fn post_json(app: &axum::Router, token: &str, uri: &str, body: &str) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(
            Request::post(uri)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

/// A deposit that creates nothing: the size is enough to start a task.
const START_BODY: &str = r#"{ "size_bytes": 10, "title": "Essai", "space": "journal" }"#;

#[tokio::test]
async fn a_read_only_oauth_token_does_not_deposit() {
    let f = fixture();
    let (status, body) = post_json(&f.app, &f.read, "/voice/upload/start", START_BODY).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{status} {body}");
}

#[tokio::test]
async fn a_read_only_oauth_token_does_not_change_settings() {
    let f = fixture();
    let (status, body) = post_json(&f.app, &f.read, "/voice/settings", r#"{ "threads": 4 }"#).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{status} {body}");
}

#[tokio::test]
async fn an_oauth_token_with_deposit_deposits() {
    let f = fixture();
    let (status, body) = post_json(&f.app, &f.deposit, "/voice/upload/start", START_BODY).await;
    assert_eq!(status, StatusCode::CREATED, "{status} {body}");
}

#[tokio::test]
async fn an_oauth_token_with_write_deposits() {
    let f = fixture();
    let (status, body) = post_json(&f.app, &f.write, "/voice/upload/start", START_BODY).await;
    assert_eq!(status, StatusCode::CREATED, "{status} {body}");
}

#[tokio::test]
async fn an_account_key_always_deposits() {
    let f = fixture();
    let (status, body) = post_json(&f.app, &f.key, "/voice/upload/start", START_BODY).await;
    assert_eq!(status, StatusCode::CREATED, "{status} {body}");
}

/// An MCP tool call; returns the response text.
async fn tool(app: &axum::Router, token: &str, name: &str, arguments: &str) -> String {
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{name}","arguments":{arguments}}}}}"#
    );
    post_json(app, token, "/mcp", &body).await.1
}

#[tokio::test]
async fn a_key_without_right_does_not_create_a_voice_key() {
    let f = fixture();
    for token in [&f.read, &f.deposit, &f.reads_journal, &f.writes_journal, &f.health] {
        let (status, body) = post_json(&f.app, token, "/voice/keys", r#"{ "deposit": true }"#).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{status} {body}");
    }
    let (status, body) = post_json(&f.app, &f.write, "/voice/keys", r#"{ "deposit": false }"#).await;
    assert_eq!(status, StatusCode::OK, "{status} {body}");
}

#[tokio::test]
async fn the_key_list_is_for_a_key_that_writes_the_whole_account() {
    let f = fixture();
    let list = |token: String| {
        let app = f.app.clone();
        async move {
            let request = Request::get("/voice/keys")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            app.oneshot(request).await.unwrap().status()
        }
    };
    for token in [&f.read, &f.deposit, &f.reads_journal, &f.writes_journal, &f.health] {
        assert_eq!(list(token.clone()).await, StatusCode::FORBIDDEN);
    }
    for token in [&f.write, &f.key] {
        assert_eq!(list(token.clone()).await, StatusCode::OK);
    }
}

#[tokio::test]
async fn space_limits_apply_to_deposit() {
    let f = fixture();
    let elsewhere = r#"{ "size_bytes": 10, "space": "prive" }"#;
    for (token, deposit_body) in [(&f.reads_journal, START_BODY), (&f.health, START_BODY), (&f.writes_journal, elsewhere)] {
        let (status, body) = post_json(&f.app, token, "/voice/upload/start", deposit_body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{status} {body}");
        let text = tool(&f.app, token, "voice_upload_start", deposit_body).await;
        assert!(!text.contains("task_id"), "{text}");
    }
    let (status, body) = post_json(&f.app, &f.writes_journal, "/voice/upload/start", START_BODY).await;
    assert_eq!(status, StatusCode::CREATED, "{status} {body}");
}

#[tokio::test]
async fn assistant_tools_follow_the_same_rights() {
    let f = fixture();
    let text = tool(&f.app, &f.read, "voice_upload_start", START_BODY).await;
    assert!(text.contains("forbidden_scope"), "{text}");
    let text = tool(&f.app, &f.read, "voice_settings", r#"{ "threads": 2 }"#).await;
    assert!(text.contains("forbidden_scope"), "{text}");
    let text = tool(&f.app, &f.write, "voice_upload_start", START_BODY).await;
    assert!(text.contains("task_id"), "{text}");
}

#[tokio::test]
async fn the_remote_engine_requires_write_on_the_whole_account() {
    let f = fixture();
    let remote = r#"{ "remote_base": "http://127.0.0.1:1" }"#;
    for token in [&f.deposit, &f.writes_journal] {
        let (status, body) = post_json(&f.app, token, "/voice/settings", remote).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{status} {body}");
        let text = tool(&f.app, token, "voice_settings", remote).await;
        assert!(text.contains("forbidden_scope"), "{text}");
    }
    let (status, body) = post_json(&f.app, &f.write, "/voice/settings", remote).await;
    assert_eq!(status, StatusCode::OK, "{status} {body}");
}

#[tokio::test]
async fn a_read_or_health_key_neither_configures_nor_follows_nor_transcribes() {
    let f = fixture();
    for token in [&f.reads_journal, &f.health] {
        for (uri, body) in [("/voice/settings", r#"{ "threads": 2 }"#), ("/v1/audio/transcriptions", "{}")] {
            let (status, body) = post_json(&f.app, token, uri, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{uri} {status} {body}");
        }
        for (name, arguments) in [("voice_settings", r#"{ "threads": 2 }"#), ("voice_tasks", "{}")] {
            let text = tool(&f.app, token, name, arguments).await;
            assert!(text.contains("forbidden_scope") || text.contains("unknown_tool"), "{name} {text}");
        }
    }
    let (status, body) = post_json(&f.app, &f.writes_journal, "/voice/settings", r#"{ "threads": 2 }"#).await;
    assert_eq!(status, StatusCode::OK, "{status} {body}");
}

#[tokio::test]
async fn a_voice_key_with_deposit_does_not_change_settings() {
    let f = fixture();
    let (status, body) = post_json(&f.app, &f.write, "/voice/keys", r#"{ "deposit": true }"#).await;
    assert_eq!(status, StatusCode::OK, "{status} {body}");
    let key = serde_json::from_str::<serde_json::Value>(&body).unwrap()["key"].as_str().unwrap().to_string();
    for body in [r#"{ "remote_base": "http://127.0.0.1:1" }"#, r#"{ "threads": 2 }"#] {
        let (status, body) = post_json(&f.app, &key, "/voice/settings", body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{status} {body}");
    }
    let (status, body) = post_json(&f.app, &key, "/voice/upload/start", START_BODY).await;
    assert_eq!(status, StatusCode::CREATED, "{status} {body}");
}

#[tokio::test]
async fn tracking_respects_space_limits() {
    let f = fixture();
    let (status, body) = post_json(&f.app, &f.write, "/voice/upload/start", r#"{ "size_bytes": 10, "title": "Ailleurs", "space": "prive" }"#).await;
    assert_eq!(status, StatusCode::CREATED, "{status} {body}");
    let id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["task_id"].as_str().unwrap().to_string();
    let text = tool(&f.app, &f.writes_journal, "voice_tasks", "{}").await;
    assert!(!text.contains("Ailleurs"), "{text}");
    let text = tool(&f.app, &f.writes_journal, "voice_task", &format!(r#"{{ "task_id": "{id}" }}"#)).await;
    assert!(text.contains("forbidden_scope"), "{text}");
    let (status, body) = post_json(&f.app, &f.writes_journal, &format!("/voice/upload/{id}/finish"), "{}").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{status} {body}");
}
