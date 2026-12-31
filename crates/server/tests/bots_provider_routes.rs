// SPDX-License-Identifier: AGPL-3.0-only
//! Provider registry API (#264, backend): authentication, CSRF, validation,
//! account isolation and the provider test, on a throwaway instance.
#![cfg(all(feature = "bots", target_os = "linux"))]

use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use arcula_core::Store;
use arcula_server::bots::provider_config::ProvidersConfig;
use arcula_server::bots::sandbox::AdminOverride;
use arcula_server::bots::Runtime;
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Method, Request};
use http_body_util::BodyExt;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tower::ServiceExt;

const HOST: &str = "scribe.test";
const PI_STATE: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-get_state.jsonl");
const PI_TEXT: &str = include_str!("../src/bots/provider/cli/fixtures/pi-1.10.0-text.jsonl");

struct Rig {
    dir: tempfile::TempDir,
    app: arcula_server::App,
    alice: String,
    bob: String,
}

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
    drop(app.memory("alice").unwrap());
    drop(app.memory("bob").unwrap());
    Rig { dir, app, alice, bob }
}

fn router(rig: &Rig, config: ProvidersConfig) -> axum::Router {
    arcula_server::router_with_bots(rig.app.clone(), Runtime::session().with_providers_config(config))
        .layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))))
}

fn plain(rig: &Rig) -> axum::Router {
    router(rig, ProvidersConfig::from_lookup(|_| None))
}

struct Reply {
    status: u16,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

async fn call(app: &axum::Router, method: &str, path: &str, session: Option<&str>, body: Option<Value>, csrf: bool) -> Reply {
    let mut request = Request::builder().method(Method::from_bytes(method.as_bytes()).unwrap()).uri(path).header("host", HOST);
    if let Some(session) = session {
        request = request.header("cookie", format!("arcula_session={session}; arcula_csrf=csrf-value"));
    }
    if csrf {
        request = request.header("x-csrf-token", "csrf-value").header("origin", "https://scribe.test");
    }
    let body = match body {
        Some(value) => {
            request = request.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = app.clone().oneshot(request.body(body).unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply { status, body: String::from_utf8_lossy(&bytes).to_string() }
}

const BASE: &str = "/api/bots/v1/providers";

fn pi_body(id: &str) -> Value {
    json!({
        "id": id, "kind": "pi", "label": "Pi", "executable": "/opt/pi/bin/pi",
        "credential_ref": "pi-go", "default_model": "opencode-go/deepseek-v4.1-flash",
        "effort": "low", "budget_usd": 2.5, "options": {"tools": ["read", "grep"]}
    })
}

#[tokio::test]
async fn the_routes_need_a_session_and_a_csrf_token_for_changes() {
    let rig = rig();
    let app = plain(&rig);
    assert_eq!(call(&app, "GET", BASE, None, None, false).await.status, 401);
    assert_eq!(call(&app, "POST", BASE, None, Some(pi_body("a")), true).await.status, 401);
    // A signed-in person without the token is refused too.
    assert_eq!(call(&app, "POST", BASE, Some(&rig.alice), Some(pi_body("a")), false).await.status, 403);
    assert_eq!(call(&app, "DELETE", &format!("{BASE}/a"), Some(&rig.alice), None, false).await.status, 403);
    assert_eq!(call(&app, "GET", BASE, Some(&rig.alice), None, false).await.status, 200);
}

#[tokio::test]
async fn a_provider_is_created_read_updated_and_deleted() {
    let rig = rig();
    let app = plain(&rig);
    let s = Some(rig.alice.as_str());
    let reply = call(&app, "POST", BASE, s, Some(pi_body("pi-go")), true).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    let created = reply.json()["provider"].clone();
    assert_eq!(created["credential_ref"], "pi-go");
    assert_eq!(created["enabled"], true);
    assert_eq!(call(&app, "POST", BASE, s, Some(pi_body("pi-go")), true).await.status, 409);

    let listed = call(&app, "GET", BASE, s, None, false).await.json();
    assert_eq!(listed["providers"].as_array().unwrap().len(), 1);
    assert_eq!(listed["configured"], false);
    let kinds: Vec<&str> = listed["kinds"].as_array().unwrap().iter().map(|k| k["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["pi", "claude", "opencode", "codex", "demo"]);
    assert_eq!(listed["kinds"][1]["tested_version"], "2.1.322");

    let patch = json!({"enabled": false, "effort": null, "budget_usd": 4});
    let reply = call(&app, "PATCH", &format!("{BASE}/pi-go"), s, Some(patch), true).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let after = call(&app, "GET", &format!("{BASE}/pi-go"), s, None, false).await.json()["provider"].clone();
    assert_eq!((after["enabled"].clone(), after["effort"].clone(), after["budget_usd"].clone()), (json!(false), Value::Null, json!(4.0)));
    assert_eq!(after["default_model"], "opencode-go/deepseek-v4.1-flash", "untouched fields stay");

    assert_eq!(call(&app, "DELETE", &format!("{BASE}/pi-go"), s, None, true).await.status, 204);
    assert_eq!(call(&app, "GET", &format!("{BASE}/pi-go"), s, None, false).await.status, 404);
    assert_eq!(call(&app, "DELETE", &format!("{BASE}/pi-go"), s, None, true).await.status, 404);
}

#[tokio::test]
async fn nothing_that_looks_like_a_secret_is_accepted_or_stored() {
    let rig = rig();
    let app = plain(&rig);
    let s = Some(rig.alice.as_str());
    for (field, bad) in [
        ("api_key", json!("value")),
        ("token", json!("value")),
        ("credential_ref", json!("sk-abcdef0123456789")),
        ("credential_ref", json!("/etc/shadow")),
        ("credential_ref", json!("../other")),
        ("label", json!("sk-abcdef0123456789")),
        ("effort", json!("extreme")),
        ("budget_usd", json!(-3)),
        ("executable", json!("pi")),
        ("options", json!({"env": {"KEY": "x"}})),
    ] {
        let mut body = pi_body("x");
        body[field] = bad.clone();
        let reply = call(&app, "POST", BASE, s, Some(body), true).await;
        assert_eq!(reply.status, 422, "{field}={bad}: {}", reply.body);
        assert_eq!(reply.json()["error"]["code"], "invalid");
    }
    assert_eq!(call(&app, "GET", BASE, s, None, false).await.json()["providers"], json!([]));
    // The database has no column that could hold a secret value.
    let conn = Connection::open(rig.dir.path().join("accounts/alice/arcula.db")).unwrap();
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('bot_providers')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!columns.iter().any(|c| ["key", "secret", "token", "password"].iter().any(|w| c.contains(w))), "{columns:?}");
}

#[tokio::test]
async fn kind_and_id_cannot_change_and_accounts_are_separate() {
    let rig = rig();
    let app = plain(&rig);
    let alice = Some(rig.alice.as_str());
    let bob = Some(rig.bob.as_str());
    assert_eq!(call(&app, "POST", BASE, alice, Some(pi_body("mine")), true).await.status, 201);
    for body in [json!({"kind": "claude"}), json!({"id": "other"})] {
        assert_eq!(call(&app, "PATCH", &format!("{BASE}/mine"), alice, Some(body), true).await.status, 422);
    }
    assert_eq!(call(&app, "GET", &format!("{BASE}/mine"), bob, None, false).await.status, 404);
    assert_eq!(call(&app, "PATCH", &format!("{BASE}/mine"), bob, Some(json!({"enabled": false})), true).await.status, 404);
    assert_eq!(call(&app, "DELETE", &format!("{BASE}/mine"), bob, None, true).await.status, 404);
    assert_eq!(call(&app, "GET", BASE, bob, None, false).await.json()["providers"], json!([]));
    assert_eq!(call(&app, "GET", &format!("{BASE}/mine"), alice, None, false).await.status, 200);
}

#[tokio::test]
async fn a_provider_used_by_a_bot_is_not_deleted() {
    let rig = rig();
    let app = plain(&rig);
    let s = Some(rig.alice.as_str());
    assert_eq!(call(&app, "POST", BASE, s, Some(pi_body("busy")), true).await.status, 201);
    let conn = Connection::open(rig.dir.path().join("accounts/alice/arcula.db")).unwrap();
    conn.execute("INSERT INTO bots (account, space, created_at, updated_at) VALUES ('alice', 'garden', 1, 1)", []).unwrap();
    conn.execute("INSERT INTO bot_settings (account, space, provider, updated_at) VALUES ('alice', 'garden', 'busy', 2)", params![]).unwrap();
    let reply = call(&app, "DELETE", &format!("{BASE}/busy"), s, None, true).await;
    assert_eq!(reply.status, 409);
    assert_eq!(reply.json()["error"]["spaces"], json!(["garden"]));
    conn.execute("DELETE FROM bot_settings", []).unwrap();
    assert_eq!(call(&app, "DELETE", &format!("{BASE}/busy"), s, None, true).await.status, 204);
}

#[tokio::test]
async fn the_demo_provider_tests_without_a_program() {
    let rig = rig();
    let app = plain(&rig);
    let s = Some(rig.alice.as_str());
    assert_eq!(call(&app, "POST", BASE, s, Some(json!({"id": "demo", "kind": "demo"})), true).await.status, 201);
    let reply = call(&app, "POST", &format!("{BASE}/demo/test"), s, Some(json!({"prompt": "hello"})), true).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["ok"], true);
    assert_eq!(call(&app, "POST", &format!("{BASE}/demo/test"), s, Some(json!({"other": 1})), true).await.status, 400);
    assert_eq!(call(&app, "POST", &format!("{BASE}/ghost/test"), s, None, true).await.status, 404);
}

/// A pi stand-in: version, `get_state`, and one text turn.
fn fake_pi(dir: &Path) -> String {
    let exe = dir.join("pi.sh");
    std::fs::write(dir.join("state.jsonl"), PI_STATE).unwrap();
    std::fs::write(dir.join("text.jsonl"), PI_TEXT).unwrap();
    std::fs::write(
        &exe,
        r#"#!/usr/bin/env bash
d="$(dirname "$0")"
if [ "$1" = "--version" ]; then echo 1.10.0; exit 0; fi
while IFS= read -r line; do
  case "$line" in
    *get_state*) cat "$d/state.jsonl" ;;
    *'"type":"prompt"'*) cat "$d/text.jsonl" ;;
  esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    exe.to_string_lossy().into_owned()
}

#[tokio::test]
async fn a_cli_test_needs_the_provider_home_and_reports_precise_errors() {
    let rig = rig();
    let s = Some(rig.alice.as_str());
    let exe = fake_pi(rig.dir.path());
    let body = json!({"id": "pi-go", "kind": "pi", "executable": exe, "credential_ref": "pi-go", "default_model": "opencode-go/deepseek-v4.1-flash"});

    // No provider home configured.
    let app = plain(&rig);
    assert_eq!(call(&app, "POST", BASE, s, Some(body.clone()), true).await.status, 201);
    let reply = call(&app, "POST", &format!("{BASE}/pi-go/test"), s, None, true).await;
    assert_eq!((reply.status, reply.json()["error"]["code"].clone()), (503, json!("providers_home_unset")));

    // A home, but no sandbox and no override: refused, with the reason.
    let home = rig.dir.path().join("providers");
    std::fs::create_dir_all(&home).unwrap();
    let config = |admin: AdminOverride| ProvidersConfig {
        home: Some(home.clone()),
        workspace_root: rig.dir.path().join("workspaces"),
        admin,
        server_exe: None,
        harness_home: None,
        registry_base: None,
        catalogue: None,
    };
    let app = router(&rig, config(AdminOverride::default()));
    let reply = call(&app, "POST", &format!("{BASE}/pi-go/test"), s, None, true).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    // The test binary does not dispatch the sandbox helper, so the sandbox probe fails here.
    assert_eq!(reply.json()["ok"], false);
    assert_eq!(reply.json()["error"]["code"], "sandbox_unavailable", "{}", reply.body);

    // With the journaled override: the credential is missing, then present.
    let app = router(&rig, config(AdminOverride::enabled()));
    let reply = call(&app, "POST", &format!("{BASE}/pi-go/test"), s, None, true).await;
    assert_eq!(reply.json()["error"]["code"], "credential_missing", "{}", reply.body);
    let shown = call(&app, "GET", &format!("{BASE}/pi-go"), s, None, false).await.json();
    assert_eq!(shown["provider"]["credentials_present"], false);

    std::fs::create_dir_all(home.join("pi-go")).unwrap();
    std::fs::write(home.join("pi-go/auth.json"), r#"{"opencode-go":{"type":"api_key","key":"placeholder-value"}}"#).unwrap();
    let shown = call(&app, "GET", &format!("{BASE}/pi-go"), s, None, false).await.json();
    assert_eq!(shown["provider"]["credentials_present"], true);
    assert!(!shown.to_string().contains("placeholder-value"), "the credential is never shown");
    let reply = call(&app, "POST", &format!("{BASE}/pi-go/test"), s, None, true).await;
    assert_eq!(reply.json()["ok"], true, "{}", reply.body);
    let report = &reply.json()["report"];
    assert_eq!(report["version"], "1.10.0");
    assert_eq!(report["model"], "opencode-go/deepseek-v4.1-flash");
    assert_eq!(report["output_tokens"], 9);
    // The override was written to the journal before the provider started.
    let journal = std::fs::read_to_string(home.join("unconfined-journal.jsonl")).unwrap();
    assert!(journal.contains("ARCULA_BOTS_ALLOW_UNCONFINED"), "{journal}");
    // The throwaway workspace is gone.
    assert_eq!(std::fs::read_dir(rig.dir.path().join("workspaces")).map_or(0, Iterator::count), 0);
}
