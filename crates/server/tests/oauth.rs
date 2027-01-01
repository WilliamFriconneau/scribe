// SPDX-License-Identifier: AGPL-3.0-only
//! OAuth 2.1 end-to-end: metadata, dynamic registration, PKCE authorization
//! code flow, refresh, and the resulting MCP access. Bearer keys keep working.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

/// RFC 7636 appendix B test vector.
const CODE_VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const REDIRECT: &str = "http://127.0.0.1:9/callback";

fn app_with_user() -> (axum::Router, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let hashed = arcula_server::site::hash_password("correct-horse").unwrap();
    store.set_password("alice", &hashed).unwrap();
    let key = store.create_key("alice", Some("assistant")).unwrap();
    (arcula_server::router_at(store, true, path), key, dir)
}

async fn read_body(response: axum::response::Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{name}={}", urlencode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn cookie_value(response: &axum::response::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|value| {
            let value = value.split(';').next()?.trim();
            value
                .strip_prefix(&format!("{name}="))
                .map(str::to_string)
        })
}

async fn post_json(app: &axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let (status, text) = read_body(response).await;
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn post_form(
    app: &axum::Router,
    path: &str,
    cookie: &str,
    pairs: &[(&str, &str)],
) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::post(path)
                .header("content-type", "application/x-www-form-urlencoded")
                .header("cookie", cookie)
                .body(Body::from(form(pairs)))
                .unwrap(),
        )
        .await
        .unwrap()
}

fn authorize_pairs<'a>(client_id: &'a str, state: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", REDIRECT),
        ("code_challenge", CHALLENGE),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("scope", "read write"),
    ]
}

/// Walk the whole flow and return (access token, refresh token, client id).
async fn full_flow(app: &axum::Router) -> (String, String, String) {
    let (status, registered) = post_json(
        app,
        "/register",
        json!({ "client_name": "Assistant de test", "redirect_uris": [REDIRECT] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{registered}");
    let client_id = registered["client_id"].as_str().unwrap().to_string();
    assert!(registered.get("client_secret").is_none());

    let request = authorize_pairs(&client_id, "state-1");
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/authorize?{}", form(&request)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let login_csrf = cookie_value(&response, "arcula_csrf")
        .expect("first visit sets the login CSRF cookie");
    assert_eq!(response.headers().get("cache-control").and_then(|v| v.to_str().ok()), Some("no-store"));
    let (status, html) = read_body(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!login_csrf.is_empty());
    assert!(html.contains(&format!(r#"name="_csrf" value="{login_csrf}""#)));

    let response = post_form(
        app,
        "/authorize",
        &format!("arcula_csrf={login_csrf}"),
        &[
            request,
            vec![
                ("_csrf", login_csrf.as_str()),
                ("account", "alice"),
                ("password", "correct-horse"),
                ("code", ""),
            ],
        ]
        .concat(),
    )
    .await;
    let session = cookie_value(&response, "arcula_session").unwrap();
    let csrf = cookie_value(&response, "arcula_csrf").expect("login rotates the CSRF cookie");
    let (status, html) = read_body(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Autoriser l'accès"), "{html}");
    assert_ne!(csrf, login_csrf);
    assert!(html.contains(&format!(r#"name="_csrf" value="{csrf}""#)));

    let cookie = format!("arcula_session={session}; arcula_csrf={csrf}");

    let response = post_form(
        app,
        "/authorize/consent",
        &cookie,
        &[
            authorize_pairs(&client_id, "state-1"),
            vec![
                ("_csrf", csrf.as_str()),
                ("decision", "allow"),
                ("scope_read", "yes"),
                ("scope_write", "yes"),
            ],
        ]
        .concat(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let location = response.headers().get("location").unwrap().to_str().unwrap();
    assert!(location.starts_with(REDIRECT), "{location}");
    assert!(location.contains("state=state-1"));
    let code = location
        .split("code=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap()
        .to_string();

    let response = post_form(
        app,
        "/token",
        "",
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", REDIRECT),
            ("client_id", &client_id),
            ("code_verifier", CODE_VERIFIER),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let (_, text) = read_body(response).await;
    let tokens: Value = serde_json::from_str(&text).unwrap();
    let access = tokens["access_token"].as_str().unwrap().to_string();
    let refresh = tokens["refresh_token"].as_str().unwrap().to_string();
    assert_eq!(tokens["token_type"], "Bearer");
    (access, refresh, client_id)
}

async fn rpc(app: &axum::Router, token: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let (status, text) = read_body(response).await;
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[tokio::test]
async fn metadata_and_the_unauthorized_challenge_point_at_oauth() {
    let (app, _, _dir) = app_with_user();
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
    ] {
        let response = app
            .clone()
            .oneshot(Request::get(path).header("host", "scribe.example.com").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let (_, text) = read_body(response).await;
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["resource"], "https://scribe.example.com/mcp");
        assert_eq!(
            value["authorization_servers"][0],
            "https://scribe.example.com"
        );
    }
    let response = app
        .clone()
        .oneshot(Request::get("/.well-known/oauth-authorization-server").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (_, text) = read_body(response).await;
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["code_challenge_methods_supported"][0], "S256");
    assert!(value["registration_endpoint"].as_str().unwrap().ends_with("/register"));

    let response = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let challenge = response
        .headers()
        .get("www-authenticate")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(challenge.contains("resource_metadata="), "{challenge}");
}

#[tokio::test]
async fn authorization_code_flow_opens_mcp_and_bearer_keys_still_work() {
    let (app, key, _dir) = app_with_user();
    let (access, refresh, _) = full_flow(&app).await;

    let (status, init) = rpc(
        &app,
        &access,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(init["result"]["serverInfo"]["name"], "arcula");

    let (_, written) = rpc(
        &app,
        &access,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "memory_write", "arguments": { "space": "inbox", "title": "Test", "body": "via oauth" }
        }}),
    )
    .await;
    assert_eq!(written["result"]["isError"], false, "{written}");

    // The old API key is untouched.
    let (status, _) = rpc(
        &app,
        &key,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "initialize", "params": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Refresh rotates: the new pair works, the old refresh token does not.
    let response = post_form(
        &app,
        "/token",
        "",
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", "arcula_missing"),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn refresh_rotates_and_a_code_is_single_use() {
    let (app, _, _dir) = app_with_user();
    let (_, refresh, client_id) = full_flow(&app).await;

    let response = post_form(
        &app,
        "/token",
        "",
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &client_id),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let (_, text) = read_body(response).await;
    let tokens: Value = serde_json::from_str(&text).unwrap();
    let fresh = tokens["access_token"].as_str().unwrap().to_string();
    let (status, _) = rpc(
        &app,
        &fresh,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let response = post_form(
        &app,
        "/token",
        "",
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &client_id),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

/// The reply to a renewal never reached the client, which sends the same token again.
#[tokio::test]
async fn a_lost_renewal_reply_does_not_end_the_connection() {
    let (app, _, _dir) = app_with_user();
    let (_, refresh, client_id) = full_flow(&app).await;
    let renew = async |token: &str| {
        let pairs = [("grant_type", "refresh_token"), ("refresh_token", token), ("client_id", &client_id)];
        let response = post_form(&app, "/token", "", &pairs).await;
        let status = response.status();
        let reply: Value = serde_json::from_str(&read_body(response).await.1).unwrap();
        (status, reply)
    };
    let list = async |access: &str| {
        rpc(&app, access, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await.0
    };
    let (status, lost) = renew(&refresh).await;
    assert_eq!(status, StatusCode::OK);

    let (status, again) = renew(&refresh).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(list(lost["access_token"].as_str().unwrap()).await, StatusCode::UNAUTHORIZED);
    assert_eq!(list(again["access_token"].as_str().unwrap()).await, StatusCode::OK);
    let (status, next) = renew(again["refresh_token"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{next}");

    // The new pair served: the old token is now a replay, and the whole grant ends.
    let (status, reply) = renew(&refresh).await;
    assert_eq!((status, &reply["error"]), (StatusCode::BAD_REQUEST, &json!("invalid_grant")));
    assert_eq!(list(next["access_token"].as_str().unwrap()).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_wrong_verifier_is_refused() {
    let (app, _, _dir) = app_with_user();
    let (status, registered) = post_json(
        &app,
        "/register",
        json!({ "redirect_uris": [REDIRECT] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let client_id = registered["client_id"].as_str().unwrap().to_string();

    let response = post_form(
        &app,
        "/authorize",
        "arcula_csrf=c1",
        &[
            authorize_pairs(&client_id, "s"),
            vec![
                ("_csrf", "c1"),
                ("account", "alice"),
                ("password", "correct-horse"),
            ],
        ]
        .concat(),
    )
    .await;
    let session = cookie_value(&response, "arcula_session").unwrap();
    let csrf = cookie_value(&response, "arcula_csrf").unwrap();
    let cookie = format!("arcula_session={session}; arcula_csrf={csrf}");
    let response = post_form(
        &app,
        "/authorize/consent",
        &cookie,
        &[
            authorize_pairs(&client_id, "s"),
            vec![("_csrf", csrf.as_str()), ("decision", "allow"), ("scope_read", "yes")],
        ]
        .concat(),
    )
    .await;
    let location = response.headers().get("location").unwrap().to_str().unwrap();
    let code = location.split("code=").nth(1).unwrap().split('&').next().unwrap();

    let response = post_form(
        &app,
        "/token",
        "",
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", REDIRECT),
            ("client_id", &client_id),
            ("code_verifier", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let (_, text) = read_body(response).await;
    assert!(text.contains("PKCE"), "{text}");
}

#[tokio::test]
async fn read_only_scope_cannot_write() {
    let (app, _, _dir) = app_with_user();
    let (status, registered) = post_json(
        &app,
        "/register",
        json!({ "redirect_uris": [REDIRECT] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let client_id = registered["client_id"].as_str().unwrap().to_string();
    let response = post_form(
        &app,
        "/authorize",
        "arcula_csrf=c2",
        &[
            authorize_pairs(&client_id, "s"),
            vec![("_csrf", "c2"), ("account", "alice"), ("password", "correct-horse")],
        ]
        .concat(),
    )
    .await;
    let session = cookie_value(&response, "arcula_session").unwrap();
    let csrf = cookie_value(&response, "arcula_csrf").unwrap();
    let cookie = format!("arcula_session={session}; arcula_csrf={csrf}");
    let response = post_form(
        &app,
        "/authorize/consent",
        &cookie,
        &[
            authorize_pairs(&client_id, "s"),
            vec![("_csrf", csrf.as_str()), ("decision", "allow"), ("scope_read", "yes")],
        ]
        .concat(),
    )
    .await;
    let location = response.headers().get("location").unwrap().to_str().unwrap();
    let code = location.split("code=").nth(1).unwrap().split('&').next().unwrap();
    let response = post_form(
        &app,
        "/token",
        "",
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", REDIRECT),
            ("client_id", &client_id),
            ("code_verifier", CODE_VERIFIER),
        ],
    )
    .await;
    let (_, text) = read_body(response).await;
    let tokens: Value = serde_json::from_str(&text).unwrap();
    let access = tokens["access_token"].as_str().unwrap();

    let (_, written) = rpc(
        &app,
        access,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "memory_write", "arguments": { "space": "inbox", "title": "Refus", "body": "sans droit" }
        }}),
    )
    .await;
    assert_eq!(written["result"]["isError"], true);
    assert!(written["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("space_not_allowed"));
}

#[tokio::test]
async fn an_unregistered_redirect_uri_is_refused_without_redirect() {
    let (app, _, _dir) = app_with_user();
    let (_, registered) = post_json(
        &app,
        "/register",
        json!({ "redirect_uris": [REDIRECT] }),
    )
    .await;
    let client_id = registered["client_id"].as_str().unwrap().to_string();
    let response = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/authorize?response_type=code&client_id={client_id}&redirect_uri=https%3A%2F%2Fevil.example%2Fcb&code_challenge={CHALLENGE}&code_challenge_method=S256"
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get("location").is_none());
    let (_, html) = read_body(response).await;
    assert!(html.contains("Autorisation impossible"));
}

#[tokio::test]
async fn a_native_health_sender_gets_one_space_and_can_revoke() {
    let (app, _, _dir) = app_with_user();
    let redirect = "org.example.sender:/oauth";
    for bad in ["javascript:alert(1)", "data:text/html,x", "sender:/oauth", "org.example.sender:oauth"] {
        let (status, _) = post_json(&app, "/register", json!({ "redirect_uris": [bad] })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (status, registered) = post_json(&app, "/register", json!({ "client_name": "Envoi", "redirect_uris": [redirect] })).await;
    assert_eq!(status, StatusCode::CREATED, "{registered}");
    let client_id = registered["client_id"].as_str().unwrap().to_string();
    let mut request = authorize_pairs(&client_id, "state-h");
    request.retain(|(name, _)| !matches!(*name, "scope" | "redirect_uri"));
    request.extend([("scope", "health"), ("redirect_uri", redirect)]);

    let login = vec![("_csrf", "csrf1"), ("account", "alice"), ("password", "correct-horse"), ("code", "")];
    let response = post_form(&app, "/authorize", "arcula_csrf=csrf1", &[request.clone(), login].concat()).await;
    let session = cookie_value(&response, "arcula_session").unwrap();
    let csrf = cookie_value(&response, "arcula_csrf").unwrap();
    let (_, html) = read_body(response).await;
    assert!(html.contains(r#"<option value="health" selected>"#), "{html}");
    assert!(!html.contains("scope_read"), "{html}");
    let cookie = format!("arcula_session={session}; arcula_csrf={csrf}");
    let consent = vec![("_csrf", csrf.as_str()), ("decision", "allow"), ("space", "health")];
    let response = post_form(&app, "/authorize/consent", &cookie, &[request.clone(), consent].concat()).await;
    let location = response.headers().get("location").unwrap().to_str().unwrap().to_string();
    assert!(location.starts_with(redirect), "{location}");
    let code = location.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string();

    let response = post_form(&app, "/token", "", &[
        ("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", redirect),
        ("client_id", &client_id), ("code_verifier", CODE_VERIFIER),
    ]).await;
    let (_, text) = read_body(response).await;
    let tokens: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(tokens["scope"], "health:health", "{tokens}");
    assert_eq!(tokens["space"], "health");
    let access = tokens["access_token"].as_str().unwrap();
    let refresh = tokens["refresh_token"].as_str().unwrap();

    let call = |name: &str, arguments: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } });
    let (_, reply) = rpc(&app, access, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await;
    let names: Vec<&str> = reply["result"]["tools"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
    assert_eq!(names, vec!["health_ingest", "health_targets", "health_status", "health_raw_put", "health_symptoms", "health_statuses", "health_moods", "health_measures", "health_workouts", "health_food", "whoami", "spaces_list"]);
    // Every health kind passes with a signed-in sender, workouts included.
    let record = json!({ "kind": "workout", "id": "w1", "data": { "date": "2026-01-02", "type": "running", "duration_min": 10 } });
    let (_, reply) = rpc(&app, access, call("health_ingest", json!({ "space": "health", "source": "apple-sante", "records": [record] }))).await;
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let (_, reply) = rpc(&app, access, call("health_status", json!({ "space": "health" }))).await;
    assert!(reply.to_string().contains("2026-01-02"), "{reply}");
    let (_, reply) = rpc(&app, access, call("read", json!({}))).await;
    assert_eq!(reply["result"]["isError"], true, "{reply}");

    let response = post_form(&app, "/revoke", "", &[("token", refresh), ("client_id", &client_id)]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let (status, _) = rpc(&app, access, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// An assistant that asks for every advertised scope gets the memory rights, not the health grant.
#[tokio::test]
async fn asking_for_every_scope_offers_the_memory_rights() {
    let (app, _key, _dir) = app_with_user();
    let (status, client) = post_json(&app, "/register", json!({ "client_name": "Assistant", "redirect_uris": [REDIRECT] })).await;
    assert!(status.is_success(), "{client}");
    let url = format!(
        "/authorize?response_type=code&client_id={}&redirect_uri={}&code_challenge={CHALLENGE}&code_challenge_method=S256&scope={}",
        client["client_id"].as_str().unwrap(),
        urlencode(REDIRECT),
        urlencode("read write deposit health")
    );
    let response = app.clone().oneshot(Request::get(url).body(Body::empty()).unwrap()).await.unwrap();
    let (status, html) = read_body(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("read write deposit"), "{html}");
    assert!(!html.contains("health"), "{html}");
}

// ---- the Apple Health register ---------------------------------------------------------------
// All names, values and dates below are made up.

struct Register {
    app: axum::Router,
    /// Memory key with write on "health": an assistant.
    agent: String,
    /// Memory key, read only on "health".
    reader: String,
    /// Memory key, deposit only on "health".
    deposit: String,
    /// Memory key limited to the folder "other".
    folder: String,
    /// Health API key on "health": never has the register.
    health_key: String,
    _dir: tempfile::TempDir,
}

const BEFORE: [&str; 12] = [
    "health_ingest", "health_targets", "health_status", "health_raw_put", "health_symptoms",
    "health_statuses", "health_moods", "health_measures", "health_workouts", "health_food", "whoami",
    "spaces_list",
];
const WEIGHT: &str = "HKQuantityTypeIdentifierBodyMass";
const SENDER: &str = "org.example.sender:/oauth";

async fn register() -> Register {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = arcula_core::Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let hashed = arcula_server::site::hash_password("correct-horse").unwrap();
    store.set_password("alice", &hashed).unwrap();
    let key = |name: &str, scope: &str, grants: Option<&str>| store.create_key_full("alice", name, scope, None, grants).unwrap().0;
    let admin = key("desk", "admin", None);
    let agent = key("assistant", "memory", Some("health"));
    let reader = key("reader", "memory", Some("health:read"));
    let deposit = key("depositor", "memory", Some("health:deposit"));
    let folder = key("elsewhere", "memory", Some("other"));
    let health_key = key("sender", "health", Some("health"));
    let app = arcula_server::router_at(store, true, path);
    for space in ["health", "other"] {
        let (error, reply) = tool(&app, &admin, "space_create", json!({ "name": space })).await;
        assert!(!error, "{reply}");
    }
    Register { app, agent, reader, deposit, folder, health_key, _dir: dir }
}

async fn tool(app: &axum::Router, token: &str, name: &str, arguments: Value) -> (bool, Value) {
    let (_, reply) = rpc(app, token, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } })).await;
    let text = reply["result"]["content"][0]["text"].as_str().unwrap_or("");
    (reply["result"]["isError"] == json!(true), serde_json::from_str(text).unwrap_or(Value::Null))
}

async fn done(app: &axum::Router, token: &str, name: &str, arguments: Value) -> Value {
    let (error, reply) = tool(app, token, name, arguments).await;
    assert!(!error, "{name}: {reply}");
    reply
}

async fn tool_list(app: &axum::Router, token: &str) -> Vec<String> {
    let (_, reply) = rpc(app, token, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await;
    reply["result"]["tools"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str().map(str::to_string)).collect()
}

/// Signs an app in with `scope`, ticking the register box or not; the consent page is returned
/// with the token reply.
async fn sign_in(app: &axum::Router, scope: &str, tick: bool) -> (String, Value) {
    let (status, registered) = post_json(app, "/register", json!({ "client_name": "Sender", "redirect_uris": [SENDER] })).await;
    assert_eq!(status, StatusCode::CREATED, "{registered}");
    let client_id = registered["client_id"].as_str().unwrap().to_string();
    let mut request = authorize_pairs(&client_id, "state-r");
    request.retain(|(name, _)| !matches!(*name, "scope" | "redirect_uri"));
    request.extend([("scope", scope), ("redirect_uri", SENDER)]);
    let login = vec![("_csrf", "csrf1"), ("account", "alice"), ("password", "correct-horse"), ("code", "")];
    let response = post_form(app, "/authorize", "arcula_csrf=csrf1", &[request.clone(), login].concat()).await;
    let session = cookie_value(&response, "arcula_session").unwrap();
    let csrf = cookie_value(&response, "arcula_csrf").unwrap();
    let (_, html) = read_body(response).await;
    let cookie = format!("arcula_session={session}; arcula_csrf={csrf}");
    let mut consent = vec![("_csrf", csrf.as_str()), ("decision", "allow"), ("space", "health")];
    if tick {
        consent.push(("scope_entries", "yes"));
    }
    let response = post_form(app, "/authorize/consent", &cookie, &[request, consent].concat()).await;
    let location = response.headers().get("location").unwrap().to_str().unwrap().to_string();
    let code = location.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string();
    let response = post_form(app, "/token", "", &[
        ("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", SENDER),
        ("client_id", &client_id), ("code_verifier", CODE_VERIFIER),
    ]).await;
    let (_, text) = read_body(response).await;
    let mut tokens: Value = serde_json::from_str(&text).unwrap();
    tokens["client_id"] = client_id.into();
    (html, tokens)
}

#[tokio::test]
async fn the_health_consent_page_names_everything_the_token_reads() {
    let (app, _, _dir) = app_with_user();
    let (page, tokens) = sign_in(&app, "health", false).await;
    let token = tokens["access_token"].as_str().unwrap().to_string();
    assert!(!page.contains("ne lit aucune valeur"), "{page}");
    // What it writes: records and the raw files of the export.
    for written in ["sommeil", "activité", "autres mesures", "symptômes et signes", "humeurs", "statuts de santé", "fichiers bruts"] {
        assert!(page.contains(written), "{written}: {page}");
    }
    for tool in tool_list(&app, &token).await {
        // A new tool of the health token has to be sorted here, and said on the page if it reads.
        let named = match tool.as_str() {
            "health_symptoms" => "symptômes",
            "health_statuses" => "statuts de santé",
            "health_moods" => "humeurs",
            "health_measures" => "mesures",
            "health_workouts" => "séances",
            "health_food" => "alimentation",
            "health_ingest" | "health_raw_put" | "health_targets" | "health_status" | "whoami" | "spaces_list" => continue,
            other => panic!("the consent page does not cover {other}"),
        };
        let read = page.split_once("Elle pourra aussi lire").expect("reading announced").1;
        assert!(read.contains(named), "{tool}: {page}");
    }
    // Nothing of the account outside health: the list of its keys is refused.
    let request = axum::http::Request::get("/voice/keys")
        .header("authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

async fn app_token(app: &axum::Router) -> String {
    sign_in(app, "health entries", true).await.1["access_token"].as_str().unwrap().to_string()
}

fn weight(value: f64, start: &str) -> Value {
    json!({ "type": WEIGHT, "value": value, "unit": "kg", "start": start, "label": "weighed" })
}

#[tokio::test]
async fn the_register_right_is_asked_off_by_default_and_changes_no_other_token() {
    let r = register().await;
    // An app that does not ask for it sees no box and gets the same token and tools as before.
    let (page, plain) = sign_in(&r.app, "health", true).await;
    assert!(!page.contains("scope_entries"), "{page}");
    assert_eq!(plain["scope"], "health:health");
    let plain = plain["access_token"].as_str().unwrap();
    assert_eq!(tool_list(&r.app, plain).await, BEFORE);
    for name in ["health_entry_list", "health_entry_state", "health_entry_add", "health_entry_cancel"] {
        let (error, reply) = tool(&r.app, plain, name, json!({})).await;
        assert!(error && reply.to_string().contains("unknown_tool"), "{name}: {reply}");
    }
    // Asked: the box is there and not ticked. Left so, nothing more is granted.
    let (page, unticked) = sign_in(&r.app, "health entries", false).await;
    let line = page.lines().find(|line| line.contains("scope_entries")).expect("the box");
    assert!(!line.contains("checked"), "{line}");
    assert_eq!(unticked["scope"], "health:health");
    let unticked = unticked["access_token"].as_str().unwrap();
    assert_eq!(tool_list(&r.app, unticked).await, BEFORE);
    let (error, _) = tool(&r.app, unticked, "health_entry_list", json!({})).await;
    assert!(error);
    // Ticked: two tools more, and the refresh keeps the right.
    let (_, tokens) = sign_in(&r.app, "health entries", true).await;
    assert_eq!(tokens["scope"], "health:health entries", "{tokens}");
    assert_eq!(tokens["space"], "health");
    let response = post_form(&r.app, "/token", "", &[
        ("grant_type", "refresh_token"), ("refresh_token", tokens["refresh_token"].as_str().unwrap()),
        ("client_id", tokens["client_id"].as_str().unwrap()),
    ]).await;
    let (_, text) = read_body(response).await;
    let renewed: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((renewed["scope"].as_str(), renewed["space"].as_str()), (Some("health:health entries"), Some("health")), "{renewed}");
    let access = renewed["access_token"].as_str().unwrap();
    let mut wanted = BEFORE.to_vec();
    wanted.splice(10..10, ["health_entry_list", "health_entry_state"]);
    assert_eq!(tool_list(&r.app, access).await, wanted);
    // The right opens the register and nothing else.
    for name in ["health_entry_add", "health_entry_cancel", "read", "recall", "base_rows", "health_day"] {
        let (error, reply) = tool(&r.app, access, name, json!({})).await;
        assert!(error, "{name}: {reply}");
    }
    let (error, _) = tool(&r.app, access, "health_entry_list", json!({ "space": "other" })).await;
    assert!(error);
    assert!(tool_list(&r.app, &r.health_key).await == BEFORE);
    let (error, _) = tool(&r.app, &r.health_key, "health_entry_list", json!({})).await;
    assert!(error);
}

#[tokio::test]
async fn an_entry_goes_from_the_assistant_to_the_app_and_back() {
    let r = register().await;
    let sender = app_token(&r.app).await;
    // Without a space, the entry goes where the app reads.
    let added = done(&r.app, &r.agent, "health_entry_add", weight(70.5, "2026-01-05")).await;
    assert_eq!((added["outcome"].as_str(), added["space"].as_str()), (Some("created"), Some("health")), "{added}");
    let id = added["id"].as_str().unwrap().to_string();
    assert_eq!(added["entry"]["status"], "proposed");
    assert_eq!(added["entry"]["author"], "assistant");
    assert_eq!((added["entry"]["start"].as_str(), added["entry"]["end"].as_str()), (Some("2026-01-05"), Some("2026-01-05")));
    // The same fact again adds nothing.
    let again = done(&r.app, &r.agent, "health_entry_add", weight(70.5, "2026-01-05")).await;
    assert_eq!((again["outcome"].as_str(), again["id"].as_str()), (Some("unchanged"), Some(id.as_str())), "{again}");
    let listed = done(&r.app, &sender, "health_entry_list", json!({ "status": ["proposed"] })).await;
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["items"][0]["value"], 70.5);
    let written = done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 1, "status": "written" })).await;
    assert_eq!((written["outcome"].as_str(), written["entry"]["written_version"].as_u64()), (Some("updated"), Some(1)), "{written}");
    let replay = done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 1, "status": "written" })).await;
    assert_eq!(replay["outcome"], "unchanged");
    // A correction is a new version to accept; the type cannot change.
    let mut corrected = weight(71.0, "2026-01-05");
    corrected["id"] = id.clone().into();
    let corrected = done(&r.app, &r.agent, "health_entry_add", corrected).await;
    assert_eq!((corrected["version"].as_u64(), corrected["entry"]["status"].as_str()), (Some(2), Some("proposed")), "{corrected}");
    assert_eq!(corrected["entry"]["written_version"], 1);
    let (error, _) = tool(&r.app, &r.agent, "health_entry_add", json!({ "id": id, "type": "HKQuantityTypeIdentifierHeight", "value": 1.7, "unit": "m", "start": "2026-01-05" })).await;
    assert!(error);
    // The person refuses the correction: the first version stays in Apple Health, and
    // cancelling the entry asks for its removal.
    let refused = done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 2, "status": "refused" })).await;
    assert_eq!((refused["entry"]["status"].as_str(), refused["entry"]["written_version"].as_u64()), (Some("refused"), Some(1)));
    let cancelled = done(&r.app, &r.agent, "health_entry_cancel", json!({ "id": id })).await;
    assert_eq!(cancelled["entry"]["status"], "delete_requested", "{cancelled}");
    let failed = done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 2, "status": "failed", "reason": { "code": "health_unavailable" } })).await;
    assert_eq!((failed["entry"]["status"].as_str(), failed["entry"]["reason"]["code"].as_str()), (Some("delete_requested"), Some("health_unavailable")));
    let deleted = done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 2, "status": "deleted" })).await;
    assert_eq!(deleted["entry"]["status"], "deleted", "{deleted}");
    assert_eq!(deleted["entry"]["written_version"], Value::Null);
    // A report on a version that does not exist, a failure without reason, a type that is a
    // symptom: refused.
    for (token, name, args) in [
        (&sender, "health_entry_state", json!({ "id": id, "version": 9, "status": "written" })),
        (&sender, "health_entry_state", json!({ "id": id, "version": 2, "status": "failed" })),
        (&sender, "health_entry_state", json!({ "id": "none", "version": 1, "status": "written" })),
        (&r.agent, "health_entry_add", json!({ "type": "HKCategoryTypeIdentifierHeadache", "start": "2026-01-05" })),
        (&r.agent, "health_entry_add", json!({ "type": WEIGHT, "value": 70, "unit": "kg" })),
    ] {
        let (error, reply) = tool(&r.app, token, name, args.clone()).await;
        assert!(error, "{args}: {reply}");
    }
}

#[tokio::test]
async fn a_refused_cancelled_or_undone_entry_is_never_proposed_again() {
    let r = register().await;
    let sender = app_token(&r.app).await;
    for (day, end) in [("2026-01-01", "refused"), ("2026-01-02", "cancelled"), ("2026-01-03", "undone")] {
        let added = done(&r.app, &r.agent, "health_entry_add", weight(70.0, day)).await;
        let id = added["id"].as_str().unwrap().to_string();
        match end {
            "cancelled" => {
                done(&r.app, &r.agent, "health_entry_cancel", json!({ "id": id })).await;
            }
            status => {
                if status == "undone" {
                    done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 1, "status": "written" })).await;
                }
                done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 1, "status": status })).await;
            }
        }
        // Without the id, with the same id, corrected under the same id: nothing comes back.
        let mut same = weight(70.0, day);
        for (case, value) in [("new", 70.0), ("same", 70.0), ("changed", 69.0)] {
            if case != "new" {
                same["id"] = id.clone().into();
            }
            same["value"] = value.into();
            let reply = done(&r.app, &r.agent, "health_entry_add", same.clone()).await;
            assert_eq!((reply["outcome"].as_str(), reply["reason"].as_str()), (Some("ignored"), Some(end)), "{case}: {reply}");
        }
        // A late "written" from the app does not bring an undone entry back.
        if end == "undone" {
            let late = done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 1, "status": "written" })).await;
            assert_eq!(late["outcome"], "ignored");
        }
    }
    let open = done(&r.app, &sender, "health_entry_list", json!({ "status": ["proposed", "failed"] })).await;
    assert_eq!(open["total"], 0, "{open}");
    assert_eq!(done(&r.app, &sender, "health_entry_list", json!({})).await["total"], 3);
    // Cancelled while the app was writing it: it has to be removed.
    let added = done(&r.app, &r.agent, "health_entry_add", weight(72.0, "2026-01-04")).await;
    let id = added["id"].as_str().unwrap().to_string();
    done(&r.app, &r.agent, "health_entry_cancel", json!({ "id": id })).await;
    let late = done(&r.app, &sender, "health_entry_state", json!({ "id": id, "version": 1, "status": "written" })).await;
    assert_eq!(late["entry"]["status"], "delete_requested", "{late}");
}

#[tokio::test]
async fn a_retired_source_note_withdraws_the_entry_for_good() {
    let r = register().await;
    let sender = app_token(&r.app).await;
    let mut ids = Vec::new();
    for (text, day) in [("Weighed on a made up day", "2026-01-01"), ("Weighed again, also made up", "2026-01-02")] {
        let note = done(&r.app, &r.agent, "remember", json!({ "space": "health", "text": text })).await;
        let note = note["fact"]["id"].as_str().unwrap_or_else(|| note["id"].as_str().unwrap()).to_string();
        let mut entry = weight(70.0, day);
        entry["note_id"] = note.clone().into();
        let added = done(&r.app, &r.agent, "health_entry_add", entry).await;
        assert_eq!(added["entry"]["note_id"], note.as_str(), "{added}");
        ids.push((added["id"].as_str().unwrap().to_string(), note));
    }
    let (pending, written) = (ids[0].clone(), ids[1].clone());
    done(&r.app, &sender, "health_entry_state", json!({ "id": written.0, "version": 1, "status": "written" })).await;
    for (_, note) in [&pending, &written] {
        done(&r.app, &r.agent, "retire", json!({ "id": note })).await;
    }
    let status = |list: &Value, id: &str| {
        let item = list["items"].as_array().unwrap().iter().find(|item| item["id"] == id).unwrap().clone();
        (item["status"].as_str().unwrap().to_string(), item["reason"]["code"].as_str().unwrap_or("").to_string())
    };
    let listed = done(&r.app, &sender, "health_entry_list", json!({})).await;
    assert_eq!(status(&listed, &pending.0), ("cancelled".into(), "note_retired".into()));
    assert_eq!(status(&listed, &written.0), ("delete_requested".into(), "note_retired".into()));
    // Restoring the note does not bring the entry back.
    done(&r.app, &r.agent, "restore", json!({ "id": pending.1 })).await;
    let listed = done(&r.app, &sender, "health_entry_list", json!({ "since": "2026-01-01" })).await;
    assert_eq!(status(&listed, &pending.0).0, "cancelled", "{listed}");
    let removed = done(&r.app, &sender, "health_entry_state", json!({ "id": written.0, "version": 1, "status": "deleted" })).await;
    assert_eq!(removed["entry"]["status"], "deleted", "{removed}");
}

#[tokio::test]
async fn a_key_cannot_write_the_register_outside_its_right() {
    let r = register().await;
    let sender = app_token(&r.app).await;
    let added = done(&r.app, &r.agent, "health_entry_add", weight(70.0, "2026-01-01")).await;
    let id = added["id"].as_str().unwrap().to_string();
    for (key, who) in [(&r.reader, "read only"), (&r.deposit, "deposit"), (&r.folder, "other folder")] {
        let mut entry = weight(80.0, "2026-01-02");
        entry["space"] = "health".into();
        for (name, args) in [
            ("health_entry_add", entry),
            ("health_entry_cancel", json!({ "space": "health", "id": id })),
            ("health_entry_list", json!({ "space": "health" })),
            ("health_entry_state", json!({ "space": "health", "id": id, "version": 1, "status": "written" })),
        ] {
            let (error, reply) = tool(&r.app, key, name, args).await;
            assert!(error, "{who} {name}: {reply}");
        }
    }
    // The key of the other folder writes there only: the app on "health" does not see it.
    let elsewhere = done(&r.app, &r.folder, "health_entry_add", weight(80.0, "2026-01-02")).await;
    assert_eq!(elsewhere["space"], "other");
    let (error, _) = tool(&r.app, &r.folder, "health_entry_cancel", json!({ "id": id })).await;
    assert!(error);
    let listed = done(&r.app, &sender, "health_entry_list", json!({})).await;
    assert_eq!((listed["total"].as_u64(), listed["items"][0]["status"].as_str()), (Some(1), Some("proposed")), "{listed}");
}

#[tokio::test]
async fn a_noted_row_covered_by_an_entry_is_not_listed_twice_to_the_app() {
    let r = register().await;
    let (_, plain) = sign_in(&r.app, "health", false).await;
    let plain = plain["access_token"].as_str().unwrap().to_string();
    let sender = app_token(&r.app).await;
    let base = done(&r.app, &r.agent, "base_create", json!({ "space": "health", "name": "Sant\u{e9} quotidienne", "columns": [
        { "name": "date", "kind": "date" }, { "name": "poids_kg", "kind": "number" }, { "name": "source", "kind": "text" },
    ] })).await;
    let base = base["id"].as_str().or_else(|| base["base"]["id"].as_str()).unwrap().to_string();
    let added = done(&r.app, &r.agent, "base_add", json!({ "base": base, "rows": [
        { "values": { "date": "2026-01-05", "poids_kg": 70.5, "source": "assistant" } },
    ] })).await;
    let row = added[0]["row"]["id"].as_str().expect("row id").to_string();
    for token in [&plain, &sender] {
        assert_eq!(done(&r.app, token, "health_measures", json!({})).await["total"], 1);
    }
    let mut entry = weight(70.5, "2026-01-05");
    entry["source_row_id"] = row.into();
    done(&r.app, &r.agent, "health_entry_add", entry).await;
    assert_eq!(done(&r.app, &sender, "health_measures", json!({})).await["total"], 0);
    assert_eq!(done(&r.app, &plain, "health_measures", json!({})).await["total"], 1);
}
