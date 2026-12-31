// SPDX-License-Identifier: AGPL-3.0-only
//! `/api/bots/v1/harness/...`: the API of the harness manager, and the page.
//!
//! The routes run behind the guard of the bots router (credential, origin, CSRF).
//! Nothing here returns, logs or puts in an error the content of a credential: a
//! response says that an account has credentials and which providers it covers.
//! The catalogue and the installer are instance wide (one folder of programs for
//! the server user); accounts and bindings belong to the signed-in account.

use arcula_core::bots::providers::ProviderRow;
use arcula_core::bots::write::Binding;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::accounts::{self, Invalid};
use super::catalogue::{self, HarnessDef};
use super::detect;
use super::install::{self, JobState};
use super::layout::Home;
use super::{login, models, now, strings};
use crate::bots::api::{unavailable, visible};
use crate::bots::auth::Identity;
use crate::bots::provider::cli::version::Version;
use crate::bots::provider_config::{apply, validate, KINDS};
use crate::bots::web::{error, BotsState};

const MAX_BODY: usize = 16 * 1024;
const MAX_UPLOAD: usize = 1024 * 1024 + 64 * 1024;

pub fn mount(router: Router<BotsState>) -> Router<BotsState> {
    router
        .route("/api/bots/v1/harness/strings", get(strings_route))
        .route("/api/bots/v1/harness/overview", get(overview))
        .route("/api/bots/v1/harness/detect", post(detect_route))
        .route("/api/bots/v1/harness/catalogue/{id}/plan", get(plan_route))
        .route("/api/bots/v1/harness/catalogue/{id}/install", post(install_route))
        .route("/api/bots/v1/harness/catalogue/{id}/activate", post(activate))
        .route("/api/bots/v1/harness/catalogue/{id}/rollback", post(rollback))
        .route("/api/bots/v1/harness/catalogue/{id}/versions/{version}", delete(remove_version))
        .route("/api/bots/v1/harness/jobs/{job}", get(job_route))
        .route("/api/bots/v1/harness/jobs/{job}/cancel", post(job_cancel))
        .route("/api/bots/v1/harness/accounts/api-key", post(account_key))
        .route("/api/bots/v1/harness/accounts/import-pi", post(account_import))
        .route("/api/bots/v1/harness/accounts/login", post(login_start))
        .route("/api/bots/v1/harness/accounts/{id}", delete(account_delete))
        .route("/api/bots/v1/harness/logins/{login}", get(login_state))
        .route("/api/bots/v1/harness/logins/{login}/code", post(login_code))
        .route("/api/bots/v1/harness/logins/{login}/cancel", post(login_cancel))
        .route("/api/bots/v1/harness/models", get(models_route))
        .route("/api/bots/v1/harness/bind", post(bind))
        .route("/api/bots/v1/harness/folders", get(folders))
        .route("/api/bots/v1/harness/folders/{space}", put(folder_set))
}

fn refusal(r: &install::Refusal) -> Value {
    json!({ "code": r.code, "message": r.message })
}

fn fail(status: StatusCode, code: &str, message: &str) -> Response {
    error(status, code, message)
}

fn invalid(i: &Invalid) -> Response {
    let body = json!({ "error": { "code": "invalid", "field": i.field, "message": i.message } });
    (StatusCode::UNPROCESSABLE_ENTITY, Json(body)).into_response()
}

fn read_body<T: serde::de::DeserializeOwned>(bytes: &Bytes, limit: usize) -> Result<T, Response> {
    if bytes.len() > limit {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The request is too large."));
    }
    serde_json::from_slice(bytes).map_err(|_| fail(StatusCode::BAD_REQUEST, "bad_request", "The request body is not the expected JSON."))
}

fn not_configured() -> Response {
    fail(StatusCode::SERVICE_UNAVAILABLE, "not_configured", "The harness folder is not configured (ARCULA_BOTS_HARNESS_HOME).")
}

fn current_of(home: &Home, def: &HarnessDef) -> Option<(String, std::path::PathBuf)> {
    let state = home.state(&def.id);
    let version = state.current?;
    let platform = catalogue::platform()?;
    def.executables.get(platform)?.iter().find_map(|rel| {
        home.current_executable(&def.id, rel).map(|p| (version.clone(), p))
    })
}

fn job_json(id: &str, harness: &str, version: &str, s: &JobState) -> Value {
    json!({
        "id": id, "harness": harness, "version": version,
        "status": s.status.word(), "stage": s.stage,
        "done_bytes": s.done_bytes, "total_bytes": s.total_bytes,
        "package_index": s.package_index, "package_total": s.package_total,
        "log": s.log, "error": s.error.as_ref().map(refusal), "probed": s.probed,
    })
}

#[derive(Deserialize, Default)]
struct LangQuery {
    lang: Option<String>,
}

async fn strings_route(headers: HeaderMap, Query(q): Query<LangQuery>) -> Response {
    let language = match q.lang.as_deref() {
        Some("en") => crate::i18n::Language::English,
        Some("fr") => crate::i18n::Language::French,
        _ => crate::i18n::Language::negotiate(&headers),
    };
    let mut response = Json(json!({ "lang": language.code(), "strings": strings::table(language) })).into_response();
    response.headers_mut().insert(header::VARY, "accept-language".parse().expect("static header"));
    response
}

// ---- overview ----------------------------------------------------------------------------

fn provider_summary(state: &BotsState, row: &ProviderRow) -> Value {
    let credentials = state.providers.credentials_present(row);
    let executable_ok = row.executable.as_deref().map(|p| std::path::Path::new(p).is_file());
    json!({
        "id": row.id, "kind": row.kind, "label": row.label, "default_model": row.default_model,
        "effort": row.effort, "credential_ref": row.credential_ref, "enabled": row.enabled,
        "executable_present": executable_ok, "credentials_present": credentials,
    })
}

async fn overview(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let Some(store) = state.app.memory(&identity.account) else { return unavailable() };
    let rows = store.providers_of(&identity.account).unwrap_or_default();
    drop(store);
    let scope = accounts::scope_of(&identity.account);
    let runtime = state.harness.clone();
    let platform = catalogue::platform();
    let cat = runtime.catalogue();
    let home = runtime.home();
    let node = tokio::task::spawn_blocking(detect::node_version).await.ok().flatten();
    let mut harnesses = Vec::new();
    for def in &cat.harnesses {
        let (installed, current, previous, history) = match &home {
            Some(home) => {
                let st = home.state(&def.id);
                (home.installed(&def.id), st.current, st.previous, st.history.iter().rev().take(10).map(|e| json!({"at": e.at, "what": e.what, "version": e.version})).collect::<Vec<_>>())
            }
            None => (Vec::new(), None, None, Vec::new()),
        };
        let eligible_newest = def.newest_eligible(cat.min_age_days, now()).map(|v| v.version.clone());
        let update = match (&eligible_newest, &current) {
            (Some(newest), Some(cur)) => Version::parse(newest) > Version::parse(cur) && !installed.contains(newest),
            _ => false,
        };
        let node_ok = def.needs_node.as_deref().map(|range| node.as_deref().is_some_and(|n| detect::node_satisfies(n, range)));
        let versions: Vec<Value> = def
            .versions
            .iter()
            .map(|v| {
                let age = v.age_days(now());
                json!({
                    "version": v.version, "published_at": v.published_at, "age_days": age,
                    "eligible": age.is_some_and(|a| a >= cat.min_age_days), "tested": v.tested,
                    "installed": installed.contains(&v.version),
                    "size_bytes": platform.and_then(|p| v.sizes.get(p)).map(|s| s.bytes),
                })
            })
            .collect();
        harnesses.push(json!({
            "id": def.id, "kind": def.kind, "name": def.name, "summary": def.summary, "license": def.license,
            "repository": def.repository, "homepage": def.homepage, "docs": def.docs,
            "needs_node": def.needs_node, "node_ok": node_ok, "account_methods": def.accounts, "efforts": def.efforts,
            "versions": versions, "installed": installed, "current": current, "previous": previous,
            "current_ready": home.as_ref().and_then(|h| current_of(h, def)).is_some(),
            "update_available": update, "newest_eligible": eligible_newest, "history": history,
            "running_job": runtime.installer.running(&def.id).map(|j| j.id.clone()),
        }));
    }
    let accounts_list = runtime
        .accounts()
        .map(|s| {
            s.list(&scope)
                .into_iter()
                .map(|a| {
                    let reference = accounts::Store::reference(&scope, &a.id);
                    let used_by: Vec<&str> = rows.iter().filter(|r| r.credential_ref.as_deref() == Some(reference.as_str())).map(|r| r.id.as_str()).collect();
                    let mut value = serde_json::to_value(&a).unwrap_or(Value::Null);
                    value["used_by"] = json!(used_by);
                    value
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Json(json!({
        "platform": platform, "node": node, "min_age_days": cat.min_age_days,
        "harness_home": runtime.config.harness_home.as_ref().map(|p| p.display().to_string()),
        "providers_home": runtime.config.home.as_ref().map(|p| p.display().to_string()),
        "harnesses": harnesses, "accounts": accounts_list,
        "providers": rows.iter().map(|r| provider_summary(&state, r)).collect::<Vec<_>>(),
        "preset_providers": accounts::PRESET_PROVIDERS.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
        "presets": models::PRESETS,
        "kinds": KINDS,
        "needs_setup": !harnesses.iter().any(|h| h["current_ready"] == true) && !rows.iter().any(|r| r.kind != "demo"),
    }))
    .into_response()
}

async fn detect_route(State(state): State<BotsState>) -> Response {
    let ids: Vec<String> = state.harness.catalogue().harnesses.iter().map(|d| d.id.clone()).collect();
    let found = tokio::task::spawn_blocking(move || {
        ids.iter()
            .map(|id| {
                // The program has the name of the harness: pi, opencode, claude, codex.
                match detect::detect(id) {
                    Some(f) => json!({
                        "id": id, "found": true, "path": f.path.display().to_string(),
                        "version": f.version.as_ref().ok(), "error": f.version.as_ref().err(),
                    }),
                    None => json!({ "id": id, "found": false }),
                }
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    Json(json!({ "detected": found })).into_response()
}

// ---- installs ----------------------------------------------------------------------------

#[derive(Deserialize)]
struct VersionQuery {
    version: Option<String>,
}

fn build_plan<'a>(state: &'a BotsState, id: &str, version: Option<&str>) -> Result<(install::Plan, &'a HarnessDef), Response> {
    let home = state.harness.home().ok_or_else(not_configured)?;
    let cat = state.harness.catalogue();
    let def = cat.harness(id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "not_found", "Unknown harness."))?;
    let version = match version {
        Some(v) => def.version(v),
        None => def.newest_eligible(cat.min_age_days, now()),
    }
    .ok_or_else(|| fail(StatusCode::NOT_FOUND, "no_version", "No such version is offered for this harness."))?;
    let plan = install::plan(def, version, catalogue::platform(), &home, cat.min_age_days, now()).map_err(|r| {
        let status = if r.code == "already_installed" { StatusCode::CONFLICT } else { StatusCode::UNPROCESSABLE_ENTITY };
        (status, Json(json!({ "error": refusal(&r) }))).into_response()
    })?;
    Ok((plan, def))
}

fn plan_json(plan: &install::Plan, node: Option<&str>) -> Value {
    let node_ok = plan.needs_node.as_deref().map(|range| node.is_some_and(|n| detect::node_satisfies(n, range)));
    json!({
        "harness": plan.harness, "name": plan.name, "version": plan.version, "platform": plan.platform,
        "published_at": plan.published_at, "age_days": plan.age_days, "license": plan.license,
        "repository": plan.repository, "download_bytes": plan.download_bytes, "root_integrity": plan.root_integrity,
        "destination": plan.destination.display().to_string(), "steps": plan.steps, "plan_id": plan.plan_id,
        "needs_node": plan.needs_node, "node": node, "node_ok": node_ok,
        "packages": plan.packages.iter().map(|p| json!({"name": p.name, "version": p.version, "url": p.url, "integrity": p.integrity})).collect::<Vec<_>>(),
    })
}

async fn plan_route(State(state): State<BotsState>, Path(id): Path<String>, Query(q): Query<VersionQuery>) -> Response {
    let (plan, _) = match build_plan(&state, &id, q.version.as_deref()) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let node = tokio::task::spawn_blocking(detect::node_version).await.ok().flatten();
    Json(json!({ "plan": plan_json(&plan, node.as_deref()) })).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallBody {
    version: String,
    plan_id: String,
    confirm: bool,
}

async fn install_route(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>, bytes: Bytes) -> Response {
    let body: InstallBody = match read_body(&bytes, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    if !body.confirm {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "not_confirmed", "The installation must be confirmed.");
    }
    let (plan, def) = match build_plan(&state, &id, Some(&body.version)) {
        Ok(found) => found,
        Err(r) => return r,
    };
    if plan.plan_id != body.plan_id {
        return fail(StatusCode::CONFLICT, "plan_changed", "What will be installed changed since it was shown. Review it again.");
    }
    if let Some(range) = &plan.needs_node {
        let node = tokio::task::spawn_blocking(detect::node_version).await.ok().flatten();
        if !node.as_deref().is_some_and(|n| detect::node_satisfies(n, range)) {
            return fail(StatusCode::UNPROCESSABLE_ENTITY, "node_missing", &format!("{} needs Node.js {range} on the PATH of the server user.", plan.name));
        }
    }
    let home = state.harness.home().expect("checked by build_plan");
    tracing::info!(account = %identity.account, harness = %plan.harness, version = %plan.version, "harness install confirmed");
    let probe: install::ProbeFn = std::sync::Arc::new(detect::probe_version);
    match state.harness.installer.start(plan, def, home, state.harness.source(), &identity.account, probe, now) {
        Ok(job) => {
            let snapshot = job.snapshot();
            (StatusCode::ACCEPTED, Json(json!({ "job": job_json(&job.id, &job.harness, &job.version, &snapshot) }))).into_response()
        }
        Err(r) => (StatusCode::CONFLICT, Json(json!({ "error": refusal(&r) }))).into_response(),
    }
}

async fn job_route(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(job): Path<String>) -> Response {
    match state.harness.installer.job(&job).filter(|j| j.account == identity.account) {
        Some(j) => Json(json!({ "job": job_json(&j.id, &j.harness, &j.version, &j.snapshot()) })).into_response(),
        None => fail(StatusCode::NOT_FOUND, "not_found", "Unknown installation."),
    }
}

async fn job_cancel(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(job): Path<String>) -> Response {
    match state.harness.installer.job(&job).filter(|j| j.account == identity.account) {
        Some(j) => {
            j.request_cancel();
            Json(json!({ "job": job_json(&j.id, &j.harness, &j.version, &j.snapshot()) })).into_response()
        }
        None => fail(StatusCode::NOT_FOUND, "not_found", "Unknown installation."),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionBody {
    version: String,
}

fn find_def<'a>(cat: &'a catalogue::Catalogue, id: &str) -> Result<&'a HarnessDef, Response> {
    cat.harness(id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "not_found", "Unknown harness."))
}

async fn activate(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>, bytes: Bytes) -> Response {
    let body: VersionBody = match read_body(&bytes, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let (Some(home), def) = (state.harness.home(), find_def(state.harness.catalogue(), &id)) else { return not_configured() };
    let def = match def {
        Ok(d) => d,
        Err(r) => return r,
    };
    match home.activate(&def.id, &body.version, now(), "activated") {
        Ok(()) => {
            tracing::info!(account = %identity.account, harness = %def.id, version = %body.version, "harness version activated");
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => fail(StatusCode::UNPROCESSABLE_ENTITY, "not_installed", &e.to_string()),
    }
}

async fn rollback(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    let (Some(home), def) = (state.harness.home(), find_def(state.harness.catalogue(), &id)) else { return not_configured() };
    let def = match def {
        Ok(d) => d,
        Err(r) => return r,
    };
    // The target must start before the switch.
    let target = home.state(&def.id).previous;
    if let (Some(target), Some(platform)) = (target, catalogue::platform()) {
        let candidates = def.executables.get(platform).cloned().unwrap_or_default();
        let exe = candidates.iter().map(|rel| home.version_dir(&def.id, &target).join(rel)).find(|p| p.is_file());
        let probed = match exe {
            Some(path) => tokio::task::spawn_blocking(move || detect::probe_version(&path)).await.unwrap_or_else(|_| Err("probe failed".into())),
            None => Err("the previous version has no program".into()),
        };
        if let Err(why) = probed {
            return fail(StatusCode::UNPROCESSABLE_ENTITY, "probe_failed", &format!("The previous version does not start: {why}"));
        }
    }
    match home.rollback(&def.id, now()) {
        Ok(version) => {
            tracing::info!(account = %identity.account, harness = %def.id, version = %version, "harness rolled back");
            Json(json!({ "ok": true, "version": version })).into_response()
        }
        Err(e) => fail(StatusCode::UNPROCESSABLE_ENTITY, "no_previous", &e.to_string()),
    }
}

async fn remove_version(State(state): State<BotsState>, Path((id, version)): Path<(String, String)>) -> Response {
    let (Some(home), def) = (state.harness.home(), find_def(state.harness.catalogue(), &id)) else { return not_configured() };
    let def = match def {
        Ok(d) => d,
        Err(r) => return r,
    };
    match home.remove(&def.id, &version, now()) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::CONFLICT, "kept", &e.to_string()),
    }
}

// ---- accounts ----------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyBody {
    id: String,
    label: String,
    kind: String,
    provider: String,
    key: String,
}

async fn account_key(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let body: KeyBody = match read_body(&bytes, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(store) = state.harness.accounts() else { return not_configured() };
    let scope = accounts::scope_of(&identity.account);
    match store.put_api_key(&scope, &body.id, &body.label, &body.kind, &body.provider, &body.key, now()) {
        Ok(account) => {
            // The name of the account and of the provider are logged; the key never is.
            tracing::info!(account = %identity.account, name = %account.id, kind = %account.kind, "account key stored");
            (StatusCode::CREATED, Json(json!({ "account": account }))).into_response()
        }
        Err(i) => invalid(&i),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportBody {
    id: String,
    label: String,
    content: String,
}

async fn account_import(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let body: ImportBody = match read_body(&bytes, MAX_UPLOAD) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(store) = state.harness.accounts() else { return not_configured() };
    let scope = accounts::scope_of(&identity.account);
    match store.import_pi_auth(&scope, &body.id, &body.label, body.content.as_bytes(), now()) {
        Ok(account) => {
            tracing::info!(account = %identity.account, name = %account.id, "pi credentials imported");
            (StatusCode::CREATED, Json(json!({ "account": account }))).into_response()
        }
        Err(i) => invalid(&i),
    }
}

async fn account_delete(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    let Some(store) = state.harness.accounts() else { return not_configured() };
    let scope = accounts::scope_of(&identity.account);
    let reference = accounts::Store::reference(&scope, &id);
    let Some(memory) = state.app.memory(&identity.account) else { return unavailable() };
    let users: Vec<String> = memory
        .providers_of(&identity.account)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.credential_ref.as_deref() == Some(reference.as_str()))
        .map(|r| r.id)
        .collect();
    drop(memory);
    if !users.is_empty() {
        let body = json!({ "error": { "code": "in_use", "message": "A provider still uses this account.", "providers": users } });
        return (StatusCode::CONFLICT, Json(body)).into_response();
    }
    match store.delete(&scope, &id) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => fail(StatusCode::NOT_FOUND, "not_found", "Unknown account."),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "io", "The account could not be removed."),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginBody {
    id: String,
    label: String,
    kind: String,
}

async fn login_start(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let body: LoginBody = match read_body(&bytes, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let (Some(store), Some(home)) = (state.harness.accounts(), state.harness.home()) else { return not_configured() };
    let Some(def) = state.harness.catalogue().harnesses.iter().find(|h| h.kind == body.kind) else {
        return fail(StatusCode::NOT_FOUND, "not_found", "Unknown harness.");
    };
    let Some((_, executable)) = current_of(&home, def) else {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "not_installed", "Install this harness first.");
    };
    let scope = accounts::scope_of(&identity.account);
    let (account, dir) = match store.create_subscription(&scope, &body.id, &body.label, &body.kind, now()) {
        Ok(found) => found,
        Err(i) => return invalid(&i),
    };
    let Some(file) = accounts::credential_file(&body.kind) else { return fail(StatusCode::UNPROCESSABLE_ENTITY, "invalid", "No sign-in for this harness.") };
    match state.harness.logins.start(&identity.account, &account.id, &body.kind, &executable, &dir, file) {
        Ok(started) => {
            tracing::info!(account = %identity.account, name = %account.id, kind = %body.kind, "guided sign-in started");
            let s = started.snapshot();
            (StatusCode::ACCEPTED, Json(json!({ "login": login_json(&started.id, &started.account, &started.kind, &started.command_line, &s) }))).into_response()
        }
        Err(why) => fail(StatusCode::CONFLICT, "login_failed", &why),
    }
}

fn login_json(id: &str, account: &str, kind: &str, command: &str, s: &login::LoginState) -> Value {
    json!({
        "id": id, "account": account, "kind": kind, "command": command, "status": s.status.word(),
        "url": s.url, "device_code": s.device_code, "wants_code": s.wants_code, "lines": s.lines, "message": s.message,
    })
}

fn find_login(state: &BotsState, identity: &Identity, id: &str) -> Result<std::sync::Arc<login::Login>, Response> {
    state
        .harness
        .logins
        .get(id)
        .filter(|l| l.scribe_account == identity.account)
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "not_found", "Unknown sign-in."))
}

async fn login_state(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    match find_login(&state, &identity, &id) {
        Ok(l) => Json(json!({ "login": login_json(&l.id, &l.account, &l.kind, &l.command_line, &l.snapshot()) })).into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodeBody {
    code: String,
}

async fn login_code(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>, bytes: Bytes) -> Response {
    let body: CodeBody = match read_body(&bytes, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let login = match find_login(&state, &identity, &id) {
        Ok(l) => l,
        Err(r) => return r,
    };
    match login.send_code(&body.code) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err("invalid_code") => fail(StatusCode::UNPROCESSABLE_ENTITY, "invalid_code", "The code has spaces or is empty; paste it again."),
        Err(_) => fail(StatusCode::CONFLICT, "not_running", "The sign-in is not waiting for a code."),
    }
}

async fn login_cancel(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    match find_login(&state, &identity, &id) {
        Ok(l) => {
            l.cancel();
            Json(json!({ "ok": true })).into_response()
        }
        Err(r) => r,
    }
}

// ---- models ------------------------------------------------------------------------------

#[derive(Deserialize)]
struct ModelsQuery {
    harness: String,
    account: Option<String>,
}

async fn models_route(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Query(q): Query<ModelsQuery>) -> Response {
    let def = match find_def(state.harness.catalogue(), &q.harness) {
        Ok(d) => d,
        Err(r) => return r,
    };
    let executable = state.harness.home().and_then(|h| current_of(&h, def)).map(|(_, p)| p);
    let scope = accounts::scope_of(&identity.account);
    let dir = match (&q.account, state.harness.accounts()) {
        (Some(id), Some(store)) if accounts::check_id(id).is_ok() && store.exists(&scope, id) => Some(store.dir(&scope, id)),
        (Some(_), _) => return fail(StatusCode::NOT_FOUND, "not_found", "Unknown account."),
        _ => None,
    };
    let kind = def.kind.clone();
    match tokio::task::spawn_blocking(move || models::list(&kind, executable.as_deref(), dir.as_deref())).await {
        Ok(Ok(listing)) => Json(json!({ "listing": listing })).into_response(),
        Ok(Err(why)) => (StatusCode::OK, Json(json!({ "listing": { "source": "error", "models": [], "note": why } }))).into_response(),
        Err(_) => unavailable(),
    }
}

// ---- binding a harness, a model, an account and an effort ------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BindBody {
    harness: String,
    account: String,
    model: Option<String>,
    effort: Option<String>,
    id: Option<String>,
    label: Option<String>,
    budget_usd: Option<f64>,
    /// `managed` (the version this manager installed) or `detected` (a copy found on the machine).
    source: Option<String>,
}

async fn bind(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let body: BindBody = match read_body(&bytes, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let def = match find_def(state.harness.catalogue(), &body.harness) {
        Ok(d) => d,
        Err(r) => return r,
    };
    let (Some(store), Some(home)) = (state.harness.accounts(), state.harness.home()) else { return not_configured() };
    let scope = accounts::scope_of(&identity.account);
    if accounts::check_id(&body.account).is_err() {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "invalid", "Unknown account.");
    }
    let Some(account) = store.describe(&scope, &body.account) else {
        return fail(StatusCode::NOT_FOUND, "not_found", "Unknown account.");
    };
    if account.kind != def.kind {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "account_kind", "This account belongs to another harness.");
    }
    if !account.credentials_present {
        return fail(StatusCode::UNPROCESSABLE_ENTITY, "credentials_missing", "This account has no credentials yet.");
    }
    let (executable, read_only) = if body.source.as_deref() == Some("detected") {
        let program = def.id.clone();
        match tokio::task::spawn_blocking(move || detect::find_program(&program)).await.ok().flatten() {
            Some(path) => (path, Vec::new()),
            None => return fail(StatusCode::UNPROCESSABLE_ENTITY, "not_found", "No copy of this program was found on the machine."),
        }
    } else {
        match current_of(&home, def) {
            Some((_, path)) => (path, vec![home.dir(&def.id).display().to_string()]),
            None => return fail(StatusCode::UNPROCESSABLE_ENTITY, "not_installed", "Install this harness first."),
        }
    };
    let id = body.id.clone().unwrap_or_else(|| {
        if body.account.starts_with(&format!("{}-", def.id)) { body.account.clone() } else { format!("{}-{}", def.id, body.account) }
    });
    let mut row = ProviderRow {
        id: String::new(), kind: String::new(), label: String::new(), executable: None, version_policy: "warn".into(), version_pin: None,
        credential_ref: None, default_model: None, effort: None, budget_usd: None, enabled: true, options: "{}".into(), created_at: now(), updated_at: now(),
    };
    let Some(memory) = state.app.memory(&identity.account) else { return unavailable() };
    let existing = memory.provider_get(&identity.account, &id).ok().flatten();
    if let Some(found) = &existing {
        row = found.clone();
    }
    let creating = existing.is_none();
    let mut patch = json!({
        "executable": executable.display().to_string(),
        "credential_ref": accounts::Store::reference(&scope, &body.account),
        "default_model": body.model, "effort": body.effort, "budget_usd": body.budget_usd,
        "options": { "read_only": read_only },
    });
    if creating {
        patch["id"] = json!(id);
        patch["kind"] = json!(def.kind);
        patch["label"] = json!(body.label.clone().unwrap_or_else(|| format!("{} / {}", def.name, account.label)));
    } else if let Some(label) = &body.label {
        patch["label"] = json!(label);
    }
    if let Err(i) = apply(&mut row, &patch, creating).and_then(|()| validate(&row)) {
        let body = json!({ "error": { "code": "invalid", "field": i.field, "message": i.message } });
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(body)).into_response();
    }
    row.updated_at = now();
    let saved = if creating { memory.provider_insert(&identity.account, &row) } else { memory.provider_replace(&identity.account, &row) };
    match saved {
        Ok(true) => {
            tracing::info!(account = %identity.account, provider = %row.id, kind = %row.kind, "provider bound by the harness manager");
            (if creating { StatusCode::CREATED } else { StatusCode::OK }, Json(json!({ "provider": provider_summary(&state, &row) }))).into_response()
        }
        Ok(false) => fail(StatusCode::CONFLICT, "exists", "A provider with this id already exists."),
        Err(_) => unavailable(),
    }
}

// ---- folders: the binding of a bot branch, with inheritance ----------------------------

struct Resolved {
    value: Option<String>,
    from: Option<String>,
}

/// The value of each field at a space: its own, else the nearest ancestor's.
fn effective(spaces: &BTreeMap<String, Option<String>>, own: &BTreeMap<String, arcula_core::bots::read::SettingsRow>, space: &str) -> [Resolved; 3] {
    let mut out = [Resolved { value: None, from: None }, Resolved { value: None, from: None }, Resolved { value: None, from: None }];
    let mut current = Some(space.to_string());
    let mut guard = 0;
    while let Some(id) = current {
        if let Some(row) = own.get(&id) {
            for (slot, value) in out.iter_mut().zip([&row.provider, &row.model, &row.effort]) {
                if slot.value.is_none() {
                    if let Some(v) = value.clone() {
                        slot.value = Some(v);
                        slot.from = Some(id.clone());
                    }
                }
            }
        }
        guard += 1;
        if guard > 64 || out.iter().all(|r| r.value.is_some()) {
            break;
        }
        current = spaces.get(&id).cloned().flatten();
    }
    out
}

fn effective_json(r: &[Resolved; 3]) -> Value {
    let one = |x: &Resolved| json!({ "value": x.value, "from": x.from });
    json!({ "provider": one(&r[0]), "model": one(&r[1]), "effort": one(&r[2]) })
}

async fn folders(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let Some(store) = state.app.memory(&identity.account) else { return unavailable() };
    let Ok(replayed) = store.state() else { return unavailable() };
    let Ok(own) = store.bot_settings_of(&identity.account) else { return unavailable() };
    let spaces = visible(&replayed, &identity.account);
    let list: Vec<Value> = spaces
        .iter()
        .map(|(id, parent)| {
            let mine = own.get(id);
            json!({
                "id": id, "parent": parent, "label": crate::bots::api::label_of(&replayed, &identity.account, id),
                "own": { "provider": mine.and_then(|m| m.provider.clone()), "model": mine.and_then(|m| m.model.clone()), "effort": mine.and_then(|m| m.effort.clone()) },
                "effective": effective_json(&effective(&spaces, &own, id)),
            })
        })
        .collect();
    Json(json!({ "folders": list })).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderBody {
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
}

async fn folder_set(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let body: FolderBody = match read_body(&bytes, MAX_BODY) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(store) = state.app.memory(&identity.account) else { return unavailable() };
    let Ok(replayed) = store.state() else { return unavailable() };
    let spaces = visible(&replayed, &identity.account);
    if !spaces.contains_key(&space) {
        return fail(StatusCode::NOT_FOUND, "not_found", "Unknown space.");
    }
    let bad = |field: &str, message: &str| {
        (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": { "code": "invalid", "field": field, "message": message } }))).into_response()
    };
    let mut kind: Option<String> = None;
    if let Some(provider) = &body.provider {
        match store.provider_get(&identity.account, provider) {
            Ok(Some(row)) => kind = Some(row.kind),
            Ok(None) => return bad("provider", "Unknown provider."),
            Err(_) => return unavailable(),
        }
    }
    let plain = |t: &str| !t.is_empty() && t.len() <= 100 && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/' | '@'));
    if body.model.as_deref().is_some_and(|m| !plain(m)) {
        return bad("model", "1 to 100 characters of letters, digits and `-_.:/@`");
    }
    if let (Some(effort), Some(kind)) = (&body.effort, &kind) {
        let ok = match kind.as_str() {
            "pi" => crate::bots::provider::cli::pi::THINKING_LEVELS.contains(&effort.as_str()),
            "claude" => crate::bots::provider::cli::claude::EFFORTS.contains(&effort.as_str()),
            "codex" => crate::bots::provider::cli::codex::EFFORTS.contains(&effort.as_str()),
            "opencode" => crate::bots::provider::cli::opencode::effort_ok(effort),
            _ => false,
        };
        if !ok {
            return bad("effort", "This effort is not offered by that harness.");
        }
    } else if body.effort.as_deref().is_some_and(|e| !plain(e)) {
        return bad("effort", "Not a valid effort.");
    }
    let binding = Binding { provider: body.provider.clone(), model: body.model.clone(), effort: body.effort.clone() };
    match store.bot_binding_set(&identity.account, &space, &binding, now()) {
        Ok(true) => {}
        Ok(false) => return fail(StatusCode::CONFLICT, "retired", "This bot was retired."),
        Err(_) => return unavailable(),
    }
    let Ok(own) = store.bot_settings_of(&identity.account) else { return unavailable() };
    tracing::info!(account = %identity.account, space = %space, "bot binding changed");
    Json(json!({ "id": space, "effective": effective_json(&effective(&spaces, &own, &space)) })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcula_core::bots::read::SettingsRow;

    fn row(provider: Option<&str>, model: Option<&str>, effort: Option<&str>) -> SettingsRow {
        SettingsRow { provider: provider.map(Into::into), model: model.map(Into::into), effort: effort.map(Into::into), ..Default::default() }
    }

    #[test]
    fn each_field_is_inherited_from_the_nearest_ancestor_that_sets_it() {
        let spaces: BTreeMap<String, Option<String>> = [("root", None), ("team", Some("root")), ("leaf", Some("team"))]
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.map(String::from)))
            .collect();
        let own: BTreeMap<String, SettingsRow> =
            [("root".to_string(), row(Some("pi-go"), Some("m1"), Some("high"))), ("team".to_string(), row(None, Some("m2"), None))].into_iter().collect();
        let r = effective(&spaces, &own, "leaf");
        assert_eq!((r[0].value.as_deref(), r[0].from.as_deref()), (Some("pi-go"), Some("root")));
        assert_eq!((r[1].value.as_deref(), r[1].from.as_deref()), (Some("m2"), Some("team")));
        assert_eq!((r[2].value.as_deref(), r[2].from.as_deref()), (Some("high"), Some("root")));
        let r = effective(&spaces, &own, "root");
        assert_eq!(r[1].from.as_deref(), Some("root"));
        // A loop in the tree cannot hang the walk.
        let looped: BTreeMap<String, Option<String>> = [("a".to_string(), Some("b".to_string())), ("b".to_string(), Some("a".to_string()))].into_iter().collect();
        assert!(effective(&looped, &BTreeMap::new(), "a")[0].value.is_none());
    }

}
