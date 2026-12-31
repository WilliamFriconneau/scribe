// SPDX-License-Identifier: AGPL-3.0-only
//! Provider routes of the bots API, under `/api/bots/v1/providers` (#264, backend).
//!
//! They run behind the guard of [`super::web`] (credential, origin, CSRF) like
//! every other route, and every row is keyed by the account of the caller.
//! No route accepts, returns or logs a secret: the registry only points at
//! credential files under the provider home.

use arcula_core::bots::providers::ProviderRow;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

use super::api::unavailable;
use super::auth::Identity;
use super::provider::cli::{claude, codex, opencode, pi, version::Range};
use super::provider::demo::DemoProvider;
use super::provider::{Event, Provider, SessionRequest, UserMessage};
use super::provider_config::{apply, dialect_for, validate, BuildError, Invalid, KINDS};
use super::web::{error, BotsState};

const MAX_BODY: usize = 16 * 1024;

fn invalid(i: &Invalid) -> Response {
    let body = json!({ "error": { "code": "invalid", "field": i.field, "message": i.message } });
    (StatusCode::UNPROCESSABLE_ENTITY, Json(body)).into_response()
}

fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "not_found", "Unknown provider.")
}

fn read_body(bytes: &Bytes) -> Result<Value, Response> {
    if bytes.len() > MAX_BODY {
        return Err(error(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The request is too large."));
    }
    let bytes: &[u8] = if bytes.is_empty() { b"{}" } else { bytes };
    serde_json::from_slice(bytes)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "bad_request", "The request body is not JSON."))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn row_json(state: &BotsState, row: &ProviderRow) -> Value {
    let options: Value = serde_json::from_str(&row.options).unwrap_or(Value::Null);
    json!({
        "id": row.id,
        "kind": row.kind,
        "label": row.label,
        "executable": row.executable,
        "version_policy": row.version_policy,
        "version_pin": row.version_pin,
        "credential_ref": row.credential_ref,
        // Whether the credential file exists. Its content is never read here.
        "credentials_present": state.providers.credentials_present(row),
        "default_model": row.default_model,
        "effort": row.effort,
        "budget_usd": row.budget_usd,
        "enabled": row.enabled,
        "options": options,
        "created_at": row.created_at,
        "updated_at": row.updated_at,
    })
}

fn kind_json(kind: &str) -> Value {
    let (program, range, efforts): (_, Option<Range>, Vec<&str>) = match kind {
        "pi" => ("pi", Some(pi::RANGE), pi::THINKING_LEVELS.to_vec()),
        "claude" => ("claude", Some(claude::RANGE), claude::EFFORTS.to_vec()),
        "opencode" => ("opencode", Some(opencode::RANGE), vec![]),
        "codex" => ("codex", Some(codex::RANGE), codex::EFFORTS.to_vec()),
        _ => ("", None, vec![]),
    };
    json!({
        "kind": kind,
        "program": program,
        "runs_program": dialect_for(kind).is_some(),
        "minimum_version": range.map(|r| r.minimum.to_string()),
        "tested_version": range.map(|r| r.tested.to_string()),
        "efforts": efforts,
    })
}

/// `GET providers`
pub async fn list(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    match store.providers_of(&identity.account) {
        Ok(rows) => Json(json!({
            "providers": rows.iter().map(|r| row_json(&state, r)).collect::<Vec<_>>(),
            "kinds": KINDS.iter().map(|k| kind_json(k)).collect::<Vec<_>>(),
            "configured": state.providers.config.home.is_some(),
        }))
        .into_response(),
        Err(_) => unavailable(),
    }
}

/// `POST providers`
pub async fn create(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    bytes: Bytes,
) -> Response {
    let body = match read_body(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let mut row = ProviderRow {
        id: String::new(),
        kind: String::new(),
        label: String::new(),
        executable: None,
        version_policy: "warn".into(),
        version_pin: None,
        credential_ref: None,
        default_model: None,
        effort: None,
        budget_usd: None,
        enabled: true,
        options: "{}".into(),
        created_at: now(),
        updated_at: now(),
    };
    if let Err(i) = apply(&mut row, &body, true).and_then(|()| validate(&row)) {
        return invalid(&i);
    }
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    match store.provider_insert(&identity.account, &row) {
        Ok(true) => {
            tracing::info!(account = %identity.account, provider = %row.id, kind = %row.kind, "provider created");
            (StatusCode::CREATED, Json(json!({ "provider": row_json(&state, &row) }))).into_response()
        }
        Ok(false) => error(StatusCode::CONFLICT, "exists", "A provider with this id already exists."),
        Err(_) => unavailable(),
    }
}

/// `GET providers/{id}`
pub async fn get(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
) -> Response {
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    match store.provider_get(&identity.account, &id) {
        Ok(Some(row)) => Json(json!({ "provider": row_json(&state, &row) })).into_response(),
        Ok(None) => not_found(),
        Err(_) => unavailable(),
    }
}

/// `PATCH providers/{id}`: the fields present change, the others stay.
pub async fn update(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = match read_body(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    let mut row = match store.provider_get(&identity.account, &id) {
        Ok(Some(row)) => row,
        Ok(None) => return not_found(),
        Err(_) => return unavailable(),
    };
    if let Err(i) = apply(&mut row, &body, false).and_then(|()| validate(&row)) {
        return invalid(&i);
    }
    row.updated_at = now();
    match store.provider_replace(&identity.account, &row) {
        Ok(true) => {
            tracing::info!(account = %identity.account, provider = %row.id, "provider updated");
            Json(json!({ "provider": row_json(&state, &row) })).into_response()
        }
        Ok(false) => not_found(),
        Err(_) => unavailable(),
    }
}

/// `DELETE providers/{id}`: refused while a bot uses the provider.
pub async fn delete(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
) -> Response {
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    match store.provider_users(&identity.account, &id) {
        Ok(users) if !users.is_empty() => {
            let body = json!({ "error": { "code": "in_use", "message": "Bots still use this provider.", "spaces": users } });
            return (StatusCode::CONFLICT, Json(body)).into_response();
        }
        Ok(_) => {}
        Err(_) => return unavailable(),
    }
    match store.provider_delete(&identity.account, &id) {
        Ok(true) => {
            tracing::info!(account = %identity.account, provider = %id, "provider deleted");
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => not_found(),
        Err(_) => unavailable(),
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct TestBody {
    prompt: Option<String>,
}

const TEST_SYSTEM: &str = "You are a connectivity test of a provider. Answer in one short sentence and use no tools.";
const TEST_PROMPT: &str = "Reply with the single word: ok.";
/// Spending cap of one test, in US dollars.
const TEST_BUDGET_USD: f64 = 0.25;
const TEST_DEADLINE: Duration = Duration::from_secs(120);

/// `POST providers/{id}/test`: a throwaway session with a one-line prompt in
/// the sandbox. Answers `200` with `ok: true` and a report, or `ok: false` and
/// the precise reason (`credential_missing`, `unauthenticated`, `over_budget`,
/// `sandbox_unavailable`, `version_refused`, `model_unavailable`,
/// `executable_unavailable`, `timeout`, `provider_error`).
pub async fn test(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body: TestBody = match read_body(&bytes).and_then(|v| {
        serde_json::from_value(v)
            .map_err(|_| error(StatusCode::BAD_REQUEST, "bad_request", "Only `prompt` is accepted."))
    }) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let prompt = body.prompt.unwrap_or_else(|| TEST_PROMPT.to_string());
    if prompt.is_empty() || prompt.len() > 500 {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid", "The prompt is 1 to 500 characters.");
    }
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    let row = match store.provider_get(&identity.account, &id) {
        Ok(Some(row)) => row,
        Ok(None) => return not_found(),
        Err(_) => return unavailable(),
    };
    drop(store);
    let Ok(_permit) = state.providers.tests.try_acquire() else {
        return error(StatusCode::TOO_MANY_REQUESTS, "busy", "Another provider test is running.");
    };

    if row.kind == "demo" {
        return Json(demo_test(&prompt).await).into_response();
    }
    if state.providers.config.home.is_none() {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "providers_home_unset",
            "The provider home is not configured (ARCULA_BOTS_PROVIDERS_HOME).",
        );
    }
    let workspace = state
        .providers
        .config
        .workspace_root
        .join(format!("{}-test-{}", row.id, uuid::Uuid::new_v4()));
    if std::fs::create_dir_all(&workspace).is_err() {
        return error(StatusCode::SERVICE_UNAVAILABLE, "workspace", "Cannot create the test workspace.");
    }
    let outcome = run(&state, &row, &workspace, &prompt).await;
    let _ = std::fs::remove_dir_all(&workspace);
    outcome
}

async fn run(state: &BotsState, row: &ProviderRow, workspace: &std::path::Path, prompt: &str) -> Response {
    let provider = match state.providers.build(row, workspace, None).await {
        Ok(provider) => provider,
        Err(BuildError::NoHome) => {
            return error(StatusCode::SERVICE_UNAVAILABLE, "providers_home_unset", "The provider home is not configured.")
        }
        Err(BuildError::Invalid(i)) => return invalid(&i),
        Err(BuildError::Sandbox(e)) => {
            return Json(json!({ "ok": false, "error": { "code": "sandbox_unavailable", "message": e.to_string() } }))
                .into_response()
        }
        Err(BuildError::Other(m)) => return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid", &m),
    };
    let cap = row.budget_usd.map_or(TEST_BUDGET_USD, |b| b.min(TEST_BUDGET_USD));
    let request = SessionRequest {
        system: TEST_SYSTEM.into(),
        model: None,
        // No tools in a test: the allow-list is empty and the budget is small.
        options: json!({ "tools": [], "budget_usd": cap }),
    };
    match provider.run_test(prompt, request, TEST_DEADLINE).await {
        Ok(report) => Json(json!({
            "ok": true,
            "report": {
                "version": report.version,
                "version_status": report.version_status,
                "model": report.model,
                "input_tokens": report.input_tokens,
                "output_tokens": report.output_tokens,
                "cached_input_tokens": report.cached_input_tokens,
                "cost_usd": report.cost_usd,
                "reply_chars": report.reply_chars,
                "elapsed_ms": report.elapsed_ms,
            }
        }))
        .into_response(),
        Err(failure) => Json(json!({
            "ok": false,
            "error": { "code": failure.code, "message": failure.message }
        }))
        .into_response(),
    }
}

/// The demo provider runs no program and needs no credential: the test only
/// shows that a session starts and streams.
async fn demo_test(prompt: &str) -> Value {
    let provider = DemoProvider::builtin();
    let started = std::time::Instant::now();
    let session = match provider.start_session(SessionRequest::default()).await {
        Ok(session) => session,
        Err(e) => return json!({ "ok": false, "error": { "code": "provider_error", "message": e.to_string() } }),
    };
    let mut chars = 0usize;
    if let Ok(mut turn) = session.send(UserMessage::new(prompt)).await {
        while let Some(event) = turn.next().await {
            if let Event::Delta { text } = event {
                chars += text.chars().count();
            }
        }
    }
    let usage = session.usage();
    session.close().await;
    json!({
        "ok": true,
        "report": {
            "version": null, "version_status": "not applicable", "model": "demo",
            "input_tokens": usage.input_tokens, "output_tokens": usage.output_tokens,
            "cached_input_tokens": usage.cached_input_tokens, "cost_usd": 0.0,
            "reply_chars": chars,
            "elapsed_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    })
}
