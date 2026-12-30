// SPDX-License-Identifier: AGPL-3.0-only
//! Routes of the autonomy engine, under `/api/bots/v1/autonomy/`.
//!
//! They sit behind the guard of the bots API (credential, origin, CSRF). The caller is the person
//! of the account; every route is about that account only. The contract is in
//! `docs/bots-autonomy.md`.

use arcula_core::bots::autonomy::budgets::{Author, Tree};
use arcula_core::bots::autonomy::goals::GoalPatch;
use arcula_core::bots::autonomy::modes::Mode;
use arcula_core::bots::autonomy::workers::{SpawnRequest, WorkerLimits};
use arcula_core::bots::autonomy::pacing::Period;
use arcula_core::bots::autonomy::queue::TicketFlags;
use arcula_core::bots::autonomy::schedule::NewTrigger;
use arcula_core::bots::autonomy::watchdog::Policy;
use arcula_core::Store;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::goals::{goal_json, micro_of};
use crate::bots::api::unavailable;
use crate::bots::auth::Identity;
use crate::bots::web::{error, BotsState};

const MAX_BODY: usize = 16 * 1024;

/// Adds the routes to the API router.
pub fn mount(router: Router<BotsState>) -> Router<BotsState> {
    router
        .route("/api/bots/v1/autonomy/status", get(status))
        .route("/api/bots/v1/autonomy/control", post(control))
        .route("/api/bots/v1/autonomy/folders", get(folders))
        .route("/api/bots/v1/autonomy/folders/{space}", put(folder_set))
        .route("/api/bots/v1/autonomy/tickets/{id}", put(ticket_set))
        .route("/api/bots/v1/autonomy/goals", get(goals).post(goal_create))
        .route("/api/bots/v1/autonomy/goals/{id}", get(goal_get).patch(goal_patch))
        .route("/api/bots/v1/autonomy/goals/{id}/cancel", post(goal_cancel))
        .route("/api/bots/v1/autonomy/goals/{id}/done", post(goal_done))
        .route("/api/bots/v1/autonomy/pacing", get(pacing))
        .route("/api/bots/v1/autonomy/limits", put(limit_set))
        .route("/api/bots/v1/autonomy/rates", put(rate_set))
        .route("/api/bots/v1/autonomy/triggers", get(triggers).post(trigger_add))
        .route("/api/bots/v1/autonomy/triggers/{name}", delete(trigger_remove))
        .route("/api/bots/v1/autonomy/webhook/{name}", post(webhook))
        .route("/api/bots/v1/autonomy/modes", get(modes))
        .route("/api/bots/v1/autonomy/modes/{space}", put(mode_set))
        .route("/api/bots/v1/autonomy/budgets", get(budgets))
        .route("/api/bots/v1/autonomy/budgets/{space}", put(budget_set))
        .route("/api/bots/v1/autonomy/workers", get(workers).post(worker_spawn))
        .route("/api/bots/v1/autonomy/workers/{id}/cancel", post(worker_cancel))
}

fn open(state: &BotsState, identity: &Identity) -> Result<Store, Response> {
    state.app.memory(&identity.account).ok_or_else(unavailable)
}

fn invalid(field: &str, message: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": { "code": "invalid", "message": message, "field": field } }))).into_response()
}

fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "not_found", "Unknown goal, ticket or trigger.")
}

fn failed(error: arcula_core::Error) -> Response {
    match error {
        arcula_core::Error::Invalid(message) => invalid("", &message),
        arcula_core::Error::NotFound(_) => not_found(),
        other => {
            tracing::warn!(error = %other, "bots: autonomy route failed");
            unavailable()
        }
    }
}

fn body(bytes: &Bytes) -> Result<Value, Response> {
    if bytes.len() > MAX_BODY {
        return Err(error(StatusCode::PAYLOAD_TOO_LARGE, "invalid", "The request is too large."));
    }
    let bytes: &[u8] = if bytes.is_empty() { b"{}" } else { bytes };
    match serde_json::from_slice::<Value>(bytes) {
        Ok(value) if value.is_object() => Ok(value),
        _ => Err(invalid("body", "The request body is not a JSON object.")),
    }
}

fn now() -> i64 {
    arcula_core::now()
}

/// The status page: the engine's picture plus what only the server knows.
pub fn status_json(state: &BotsState, store: &Store, account: &str) -> Result<Value, arcula_core::Error> {
    let policy = Policy::default();
    let mut status = store.autonomy_status(account, now(), policy.no_event_secs)?;
    let dispatcher = state.chat.dispatcher_space().to_string();
    let bound = store.bot_settings_of(account).map(|settings| settings.get(&dispatcher).is_some_and(|row| row.provider.is_some())).unwrap_or(false);
    status["dispatcher"] = json!({ "space": dispatcher, "harness_bound": bound });
    let workers = store.autonomy_workers(account, false)?;
    status["workers"] = json!({
        "created": workers.iter().filter(|w| w.state == "created").count(),
        "running": workers.iter().filter(|w| w.state == "running").count(),
        "reported": workers.iter().filter(|w| w.state == "reported").count(),
    });
    Ok(status)
}

/// `GET autonomy/status`
async fn status(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    match status_json(&state, &store, &identity.account) {
        Ok(value) => Json(value).into_response(),
        Err(error) => failed(error),
    }
}

/// `POST autonomy/control` with `{ "action": "pause" | "resume" | "kill" | "run_once" }`
async fn control(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let result = match input.get("action").and_then(Value::as_str) {
        Some("pause") => store.autonomy_set_paused(account, true, account, now()),
        Some("resume") => store.autonomy_set_paused(account, false, account, now()),
        Some("kill") => store.autonomy_set_killed(account, true, account, now()),
        Some("run_once") => store.autonomy_request_run_once(account, now()),
        _ => return invalid("action", "The action is pause, resume, kill or run_once."),
    };
    if let Err(error) = result {
        return failed(error);
    }
    match status_json(&state, &store, account) {
        Ok(value) => Json(value).into_response(),
        Err(error) => failed(error),
    }
}

/// `GET autonomy/folders`
async fn folders(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let result = (|| -> Result<Value, arcula_core::Error> {
        let queue = store.autonomy_candidates(account, now())?;
        let live = store.autonomy_live_runs(account)?;
        let settings = store.bot_settings_of(account)?;
        let configured = store.autonomy_folders(account)?;
        let mut out = Vec::new();
        for (space, row) in &settings {
            let (enabled, cap) = configured.get(space).copied().unwrap_or((true, 1));
            out.push(json!({
                "space": space,
                "harness": row.provider,
                "mode": store.autonomy_mode_of(account, space).map(|mode| mode.as_str()).unwrap_or("hybrid"),
                "enabled": enabled,
                "max_concurrent": cap,
                "queue_depth": queue.iter().filter(|c| &c.space == space).count(),
                "running": live.iter().filter(|r| &r.space == space).count(),
            }));
        }
        Ok(json!({ "folders": out }))
    })();
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => failed(error),
    }
}

/// `PUT autonomy/folders/{space}` with `{ "enabled": bool, "max_concurrent": int }`
async fn folder_set(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    match store.bot(account, &space) {
        Ok(Some(bot)) if bot.retired_at.is_none() => {}
        _ => return not_found(),
    }
    let (enabled, cap) = store.autonomy_folders(account).ok().and_then(|map| map.get(&space).copied()).unwrap_or((true, 1));
    let enabled = input.get("enabled").and_then(Value::as_bool).unwrap_or(enabled);
    let cap = match input.get("max_concurrent") {
        None => cap,
        Some(value) => match value.as_i64().filter(|v| (0..=32).contains(v)) {
            Some(cap) => cap,
            None => return invalid("max_concurrent", "The cap is a number from 0 to 32."),
        },
    };
    match store.autonomy_folder_set(account, &space, enabled, cap) {
        Ok(()) => Json(json!({ "space": space, "enabled": enabled, "max_concurrent": cap })).into_response(),
        Err(error) => failed(error),
    }
}

/// `PUT autonomy/tickets/{id}` with `{ "milestone", "on_hold", "not_before" }`
async fn ticket_set(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    // The ticket must exist and belong to the account.
    match store.card(account, &id, now()) {
        Ok(Some(_)) => {}
        _ => return not_found(),
    }
    let mut flags = TicketFlags::default();
    if let Some(value) = input.get("milestone") {
        flags.milestone = Some(match value {
            Value::Null => None,
            Value::String(text) if text.len() <= 40 => Some(text.clone()),
            _ => return invalid("milestone", "The milestone is a short text or null."),
        });
    }
    if let Some(value) = input.get("on_hold") {
        match value.as_bool() {
            Some(flag) => flags.on_hold = Some(flag),
            None => return invalid("on_hold", "on_hold is true or false."),
        }
    }
    if let Some(value) = input.get("not_before") {
        flags.not_before = Some(match value {
            Value::Null => None,
            other => match other.as_i64() {
                Some(at) => Some(at),
                None => return invalid("not_before", "not_before is a Unix time or null."),
            },
        });
    }
    if let Err(error) = store.autonomy_ticket_set(account, &id, &flags, now()) {
        return failed(error);
    }
    let state = store.autonomy_ticket(&id).unwrap_or_default();
    Json(json!({ "ticket": id, "milestone": state.milestone, "on_hold": state.on_hold, "not_before": state.not_before })).into_response()
}

#[derive(Deserialize)]
struct GoalsQuery {
    status: Option<String>,
}

/// `GET autonomy/goals?status=open|all`
async fn goals(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Query(query): Query<GoalsQuery>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let open_only = query.status.as_deref() != Some("all");
    let _ = store.autonomy_goals_refresh(account, now());
    match store.autonomy_goals(account, open_only) {
        Ok(list) => Json(json!({ "goals": list.iter().map(|goal| goal_json(&store, account, goal)).collect::<Vec<_>>() })).into_response(),
        Err(error) => failed(error),
    }
}

fn budget_of(input: &Value) -> Result<Option<(u64, String)>, Response> {
    match input.get("budget_cap") {
        None | Some(Value::Null) => Ok(None),
        Some(cap) => {
            let amount = cap.get("amount").and_then(Value::as_f64).ok_or_else(|| invalid("budget_cap", "The budget has an amount."))?;
            let micro = micro_of(amount).map_err(|message| invalid("budget_cap", &message))?;
            let currency = cap.get("currency").and_then(Value::as_str).unwrap_or("EUR").to_string();
            Ok(Some((micro, currency)))
        }
    }
}

fn folders_of(input: &Value) -> Result<Option<Vec<String>>, Response> {
    match input.get("folders") {
        None => Ok(None),
        Some(Value::Array(list)) => list
            .iter()
            .map(|item| item.as_str().map(str::to_string).ok_or_else(|| invalid("folders", "Folders are names.")))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(invalid("folders", "Folders are a list of names.")),
    }
}

/// `POST autonomy/goals`
async fn goal_create(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let Some(text) = input.get("text").and_then(Value::as_str) else { return invalid("text", "A goal needs a sentence.") };
    let folders = match folders_of(&input) {
        Ok(folders) => folders.unwrap_or_default(),
        Err(response) => return response,
    };
    let budget = match budget_of(&input) {
        Ok(budget) => budget,
        Err(response) => return response,
    };
    let dispatcher = state.chat.dispatcher_space().to_string();
    if dispatcher.is_empty() || !matches!(store.bot(account, &dispatcher), Ok(Some(bot)) if bot.retired_at.is_none()) {
        // The bot of the dispatcher folder is created on demand, like any bot.
        if dispatcher.is_empty() || !store.bot_ensure(account, &dispatcher, now()).unwrap_or(false) {
            return invalid("", "There is no dispatcher folder: set the general folder or ARCULA_BOTS_DISPATCHER_SPACE.");
        }
    }
    let priority = input.get("priority").and_then(Value::as_i64).unwrap_or(0);
    let made = store.autonomy_goal_create(
        account,
        account,
        &dispatcher,
        text,
        &folders,
        priority,
        budget.as_ref().map(|(micro, currency)| (*micro, currency.as_str())),
        &arcula_core::tickets::Actor::Person(account.to_string()),
        now(),
    );
    match made {
        Ok(goal) => (StatusCode::CREATED, Json(json!({ "goal": goal_json(&store, account, &goal) }))).into_response(),
        Err(error) => failed(error),
    }
}

/// `GET autonomy/goals/{id}`
async fn goal_get(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<i64>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let _ = store.autonomy_goals_refresh(account, now());
    match store.autonomy_goal(account, id) {
        Ok(Some(goal)) => Json(json!({ "goal": goal_json(&store, account, &goal) })).into_response(),
        Ok(None) => not_found(),
        Err(error) => failed(error),
    }
}

/// `PATCH autonomy/goals/{id}`
async fn goal_patch(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<i64>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let mut patch = GoalPatch {
        text: input.get("text").and_then(Value::as_str).map(str::to_string),
        priority: input.get("priority").and_then(Value::as_i64),
        status: input.get("status").and_then(Value::as_str).map(str::to_string),
        ..GoalPatch::default()
    };
    match folders_of(&input) {
        Ok(folders) => patch.folders = folders,
        Err(response) => return response,
    }
    if input.get("budget_cap").is_some() {
        match budget_of(&input) {
            Ok(Some((micro, currency))) => {
                patch.budget_cap_micro = Some(Some(micro));
                patch.currency = Some(currency);
            }
            Ok(None) => patch.budget_cap_micro = Some(None),
            Err(response) => return response,
        }
    }
    match store.autonomy_goal_update(account, id, &patch, now()) {
        Ok(goal) => Json(json!({ "goal": goal_json(&store, account, &goal) })).into_response(),
        Err(error) => failed(error),
    }
}

async fn close(state: BotsState, identity: Identity, id: i64, status: &str) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    match store.autonomy_goal_close(account, id, status, account, now()) {
        Ok(goal) => Json(json!({ "goal": goal_json(&store, account, &goal) })).into_response(),
        Err(error) => failed(error),
    }
}

/// `POST autonomy/goals/{id}/cancel`
async fn goal_cancel(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<i64>) -> Response {
    close(state, identity, id, "cancelled").await
}

/// `POST autonomy/goals/{id}/done`
async fn goal_done(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<i64>) -> Response {
    close(state, identity, id, "done").await
}

/// `GET autonomy/pacing`
async fn pacing(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let result = (|| -> Result<Value, arcula_core::Error> {
        Ok(json!({
            "limits": store.autonomy_pace_all(account, now())?,
            "rates": store.autonomy_rates(account)?.into_iter()
                .map(|(harness, input, output)| json!({ "harness": harness, "input_per_mtok": input as f64 / 1e6, "output_per_mtok": output as f64 / 1e6 }))
                .collect::<Vec<_>>(),
            "spend_today": store.autonomy_spend_today(account, now())?,
        }))
    })();
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => failed(error),
    }
}

/// `PUT autonomy/limits` with `{ "scope", "key", "period", "max_tokens", "max_cost", "soft_percent" }`
async fn limit_set(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let scope = input.get("scope").and_then(Value::as_str).unwrap_or("global");
    let key = input.get("key").and_then(Value::as_str).unwrap_or("");
    let Some(period) = input.get("period").and_then(Value::as_str).and_then(Period::parse) else {
        return invalid("period", "The period is day or week.");
    };
    let max_tokens = input.get("max_tokens").and_then(Value::as_u64);
    let max_cost = match input.get("max_cost") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_f64().map(micro_of) {
            Some(Ok(micro)) => Some(micro),
            _ => return invalid("max_cost", "A cost cap is a positive amount."),
        },
    };
    let soft = input.get("soft_percent").and_then(Value::as_u64).unwrap_or(80).clamp(1, 100) as u32;
    match store.autonomy_limit_set(&identity.account, scope, key, period, max_tokens, max_cost, soft) {
        Ok(()) => Json(json!({ "limits": store.autonomy_pace_all(&identity.account, now()).unwrap_or_default() })).into_response(),
        Err(error) => failed(error),
    }
}

/// `PUT autonomy/rates` with `{ "harness", "input_per_mtok", "output_per_mtok" }`
async fn rate_set(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let Some(harness) = input.get("harness").and_then(Value::as_str).filter(|h| !h.trim().is_empty()) else {
        return invalid("harness", "A rate names its harness.");
    };
    let rate = |field: &str| input.get(field).and_then(Value::as_f64).map(micro_of);
    let (Some(Ok(rate_in)), Some(Ok(rate_out))) = (rate("input_per_mtok"), rate("output_per_mtok")) else {
        return invalid("input_per_mtok", "A rate has input_per_mtok and output_per_mtok, positive amounts per million tokens.");
    };
    match store.autonomy_rate_set(&identity.account, harness, rate_in, rate_out) {
        Ok(()) => Json(json!({ "harness": harness, "input_per_mtok": rate_in as f64 / 1e6, "output_per_mtok": rate_out as f64 / 1e6 })).into_response(),
        Err(error) => failed(error),
    }
}

/// `GET autonomy/triggers`
async fn triggers(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    match store.autonomy_triggers(&identity.account) {
        Ok(list) => Json(json!({ "triggers": list.into_iter().map(|(name, kind, spec, action, enabled, next, last, fires)| json!({
            "name": name, "kind": kind, "spec": spec, "action": action, "enabled": enabled,
            "next_fire_at": next, "last_fire_at": last, "fires": fires,
        })).collect::<Vec<_>>() })).into_response(),
        Err(error) => failed(error),
    }
}

/// `POST autonomy/triggers` with `{ "name", "kind", "spec", "action", "space", "payload", "missed" }`
async fn trigger_add(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let text = |field: &str| input.get(field).and_then(Value::as_str);
    let (Some(name), Some(kind), Some(spec)) = (text("name"), text("kind"), text("spec")) else {
        return invalid("name", "A trigger has a name, a kind and a spec.");
    };
    let new = NewTrigger {
        name,
        kind,
        spec,
        action: text("action").unwrap_or("pass"),
        space: text("space"),
        payload: input.get("payload").cloned().unwrap_or_else(|| json!({})),
        run_once_when_missed: text("missed") != Some("skip"),
    };
    match store.autonomy_trigger_add(&identity.account, &new, now()) {
        Ok(_) => (StatusCode::CREATED, Json(json!({ "name": name }))).into_response(),
        Err(arcula_core::Error::Sqlite(_)) => invalid("name", "A trigger with this name exists."),
        Err(error) => failed(error),
    }
}

/// `DELETE autonomy/triggers/{name}`
async fn trigger_remove(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(name): Path<String>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    match store.autonomy_trigger_remove(&identity.account, &name) {
        Ok(true) => Json(json!({ "removed": name })).into_response(),
        Ok(false) => not_found(),
        Err(error) => failed(error),
    }
}

/// `POST autonomy/webhook/{name}`: emits the event `webhook:<name>`.
async fn webhook(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(name): Path<String>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    if name.is_empty() || name.len() > 60 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return invalid("name", "A webhook name is letters, digits, - and _.");
    }
    let payload = body(&bytes).unwrap_or_else(|_| json!({}));
    // A small, bounded payload: it is only a hint for the journal.
    let payload = if payload.to_string().len() > 2048 { json!({ "truncated": true }) } else { payload };
    match store.autonomy_emit(&identity.account, &format!("webhook:{name}"), &name, &payload, now()) {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({ "event": format!("webhook:{name}") }))).into_response(),
        Err(error) => failed(error),
    }
}

fn tree_of(store: &Store, account: &str) -> Tree {
    store.state().map(|memory| crate::bots::api::visible(&memory, account)).unwrap_or_default()
}

/// `GET autonomy/modes`: the mode of every folder, with where it comes from.
async fn modes(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    match store.autonomy_modes_refresh(account, &tree_of(&store, account)) {
        Ok(rows) => Json(json!({ "modes": rows.iter().map(|row| json!({
            "space": row.space, "mode": row.mode.as_str(), "source": row.source, "explicit": row.explicit.map(|m| m.as_str()),
        })).collect::<Vec<_>>() })).into_response(),
        Err(error) => failed(error),
    }
}

/// `PUT autonomy/modes/{space}` with `{ "mode": "plan" | "exec" | "hybrid" | null }` (null goes back to the default).
async fn mode_set(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let mode = match input.get("mode") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => match Mode::parse(text) {
            Some(mode) => Some(mode),
            None => return invalid("mode", "The mode is plan, exec or hybrid."),
        },
        Some(_) => return invalid("mode", "The mode is plan, exec or hybrid."),
    };
    let account = identity.account.as_str();
    match store.autonomy_mode_set(account, &space, mode, &tree_of(&store, account)) {
        Ok(rows) => match rows.into_iter().find(|row| row.space == space) {
            Some(row) => Json(json!({ "space": row.space, "mode": row.mode.as_str(), "source": row.source, "explicit": row.explicit.map(|m| m.as_str()) })).into_response(),
            None => not_found(),
        },
        Err(error) => failed(error),
    }
}

/// `GET autonomy/budgets`: the tree of pools with what was spent and what is left.
async fn budgets(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    match store.autonomy_budget_tree(account, &tree_of(&store, account), None, now()) {
        Ok(value) => Json(value).into_response(),
        Err(error) => failed(error),
    }
}

/// `PUT autonomy/budgets/{space}` with `{ "period", "max_tokens", "max_cost", "soft_percent", "paused", "slow" }`.
/// The owner may change any allocation; a pool that would break a rule is refused with the reason.
async fn budget_set(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let tree = tree_of(&store, account);
    let author = Author::Owner(account.to_string());
    if input.get("paused").is_some() || input.get("slow").is_some() {
        let flag = |name: &str| input.get(name).and_then(Value::as_bool);
        if let Err(error) = store.autonomy_budget_flag(account, &tree, &author, &space, flag("paused"), flag("slow"), now()) {
            return failed(error);
        }
    }
    if let Some(period) = input.get("period") {
        let Some(period) = period.as_str().and_then(Period::parse) else { return invalid("period", "The period is day or week.") };
        let max_tokens = input.get("max_tokens").and_then(Value::as_u64);
        let max_cost = match input.get("max_cost") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_f64().map(micro_of) {
                Some(Ok(micro)) => Some(micro),
                _ => return invalid("max_cost", "A cost is a positive amount."),
            },
        };
        let soft = input.get("soft_percent").and_then(Value::as_u64).unwrap_or(80).clamp(1, 100) as u32;
        if let Err(error) = store.autonomy_budget_set(account, &tree, &author, &space, period, max_tokens, max_cost, soft, now()) {
            return failed(error);
        }
    }
    match store.autonomy_budget_tree(account, &tree, Some(&space), now()) {
        Ok(value) => Json(value).into_response(),
        Err(error) => failed(error),
    }
}

fn worker_json(worker: &arcula_core::bots::autonomy::workers::Worker) -> Value {
    json!({
        "id": worker.id, "creator": worker.creator, "space": worker.space, "ticket": worker.ticket, "task": worker.task,
        "state": worker.state, "outcome": worker.outcome, "result": worker.result, "harness": worker.harness, "model": worker.model,
        "tools": worker.tools, "roles": worker.roles,
        "budget": { "max_tokens": worker.max_tokens, "max_cost": worker.max_cost_micro.map(|v| v as f64 / 1e6), "wall_seconds": worker.wall_secs },
        "ttl_until": worker.ttl_until, "input_tokens": worker.input_tokens, "output_tokens": worker.output_tokens,
        "created_at": worker.created_at, "started_at": worker.started_at, "finished_at": worker.finished_at,
    })
}

/// `GET autonomy/workers?all=1`
async fn workers(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Query(query): Query<GoalsQuery>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    match store.autonomy_workers(&identity.account, query.status.as_deref() == Some("all")) {
        Ok(list) => Json(json!({ "workers": list.iter().map(worker_json).collect::<Vec<_>>() })).into_response(),
        Err(error) => failed(error),
    }
}

/// `POST autonomy/workers` with `{ "creator"?, "space", "ticket"?, "task", "max_tokens"?, "max_cost"?, "wall_seconds", "ttl_seconds", "tools"?, "roles"?, "harness"?, "model"? }`.
/// Without a creator the owner asks; with one, the rules of that manager apply.
async fn worker_spawn(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let input = match body(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let text = |field: &str| input.get(field).and_then(Value::as_str).map(str::to_string);
    let list = |field: &str| input.get(field).and_then(Value::as_array).map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>());
    let (Some(space), Some(task)) = (text("space"), text("task")) else { return invalid("task", "A worker has a folder and a task.") };
    let max_cost_micro = match input.get("max_cost") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_f64().map(micro_of) {
            Some(Ok(micro)) => Some(micro),
            _ => return invalid("max_cost", "A cost is a positive amount."),
        },
    };
    let creator = text("creator").unwrap_or_else(|| "owner".to_string());
    let request = SpawnRequest {
        creator: creator.clone(),
        creator_worker: None,
        space,
        ticket: text("ticket"),
        task,
        max_tokens: input.get("max_tokens").and_then(Value::as_u64),
        max_cost_micro,
        wall_secs: input.get("wall_seconds").and_then(Value::as_i64).unwrap_or(0),
        ttl_secs: input.get("ttl_seconds").and_then(Value::as_i64).unwrap_or(0),
        tools: list("tools"),
        harness: text("harness"),
        model: text("model"),
        roles: list("roles").unwrap_or_default(),
    };
    let creator_mode = if creator == "owner" { None } else { store.autonomy_mode_of(account, &creator).ok() };
    match super::tools::spawn(&store, account, &request, creator_mode, &tree_of(&store, account), WorkerLimits::default(), now()) {
        Ok(worker) => (StatusCode::CREATED, Json(json!({ "worker": worker_json(&worker) }))).into_response(),
        Err(arcula_core::Error::Invalid(message)) => (StatusCode::FORBIDDEN, Json(json!({ "error": { "code": "refused", "message": message } }))).into_response(),
        Err(error) => failed(error),
    }
}

/// `POST autonomy/workers/{id}/cancel`
async fn worker_cancel(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<i64>) -> Response {
    let store = match open(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    match store.autonomy_worker_cancel(&identity.account, id, now()) {
        Ok(true) => Json(json!({ "cancelled": id })).into_response(),
        Ok(false) => not_found(),
        Err(error) => failed(error),
    }
}
