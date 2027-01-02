// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only half of the bots API, version 1 (see `docs/bots-api-draft.md`).
//!
//! Every handler runs behind the guard of [`super::web`]: the identity in the
//! request extensions is the account whose data may be read. Nothing here takes
//! an account name from the request, and a space of another account is
//! indistinguishable from a space that does not exist.

use std::collections::{BTreeMap, BTreeSet};

use arcula_core::bots::read::{BotRow, SettingsRow};
use arcula_core::State as Memory;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::auth::Identity;
use super::web::{error, BotsState};

/// Messages per page when the client does not say, and the most it can ask for.
pub const DEFAULT_PAGE: usize = 50;
pub const MAX_PAGE: usize = 200;

pub(super) fn unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The memory is busy or locked.")
}

pub(super) fn no_space() -> Response {
    error(StatusCode::NOT_FOUND, "not_found", "Unknown space.")
}

/// The memory of the caller and its replayed state.
fn memory(state: &BotsState, identity: &Identity) -> Result<(arcula_core::Store, std::sync::Arc<Memory>), Response> {
    let store = state.app.memory(&identity.account).ok_or_else(unavailable)?;
    let replayed = store.state().map_err(|_| unavailable())?;
    Ok((store, replayed))
}

/// Spaces of the account that are not retired, with their parent. This is the
/// whole perimeter of the read API: a session sees the spaces of its own
/// account. Like the memory interface, it also lists a space that only has
/// notes and was never declared.
pub(super) fn visible(memory: &Memory, account: &str) -> BTreeMap<String, Option<String>> {
    arcula_core::bots::bootstrap::live_spaces(memory, account)
}

pub(super) fn label_of(memory: &Memory, account: &str, space: &str) -> String {
    memory
        .spaces
        .get(&(account.to_string(), space.to_string()))
        .and_then(|info| info.label.clone())
        .filter(|label| !label.trim().is_empty())
        .unwrap_or_else(|| space.to_string())
}

/// `GET /api/bots/v1/session`
pub async fn session(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    headers: HeaderMap,
) -> Response {
    let mut fresh_cookie = None;
    let csrf = if state.runtime.auth.ambient() {
        let current = crate::site::csrf_token(&headers);
        if current.is_empty() {
            let token = uuid::Uuid::new_v4().simple().to_string();
            let secure = if state.app.public { "; Secure" } else { "" };
            fresh_cookie = Some(format!(
                "arcula_csrf={token}; SameSite=Lax; Path=/; Max-Age={}{secure}",
                crate::site::SESSION_TTL
            ));
            Value::String(token)
        } else {
            Value::String(current)
        }
    } else {
        Value::Null
    };
    let body = json!({
        "user": { "id": identity.account, "name": identity.account },
        "mode": identity.mode,
        "csrf": csrf,
        "capabilities": { "terminal": false },
    });
    let mut response = Json(body).into_response();
    if let Some(cookie) = fresh_cookie.and_then(|cookie| HeaderValue::from_str(&cookie).ok()) {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    response
}

/// `GET /api/bots/v1/tree`
pub async fn tree(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let (store, replayed) = match memory(&state, &identity) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    // Lazy bootstrap: a folder created since the last call gets its bot now (#226).
    match store.bots_ensure_missing(&replayed, account, &state.runtime.config.default_provider, arcula_core::now()) {
        Ok(created) if created > 0 => tracing::info!(created, "bots: created the missing bots"),
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "bots: lazy bootstrap failed"),
    }
    let (Ok(bots), Ok(settings)) = (store.bots_of(account), store.bot_settings_of(account)) else {
        return unavailable();
    };
    let spaces = visible(&replayed, account);
    // Unfinished tickets per space; a space shows its own and those of the spaces below it.
    let open = store.ticket_open_counts(account).unwrap_or_default();
    let states = bot_states(&store, account);
    let mut children: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
    for (name, parent) in &spaces {
        // A parent that is retired or unknown does not hide its children: they become roots.
        let parent = parent.clone().filter(|parent| spaces.contains_key(parent) && parent != name);
        children.entry(parent).or_default().push(name.clone());
    }
    let general_name = state.runtime.config.general_space.as_str();
    for list in children.values_mut() {
        // Roots shown in the product order: Perso, Travail, Assistants; then alphabetical.
        list.sort_by_key(|name| (root_rank(name, general_name), label_of(&replayed, account, name).to_lowercase(), name.clone()));
    }
    let mut seen = BTreeSet::new();
    let roots = children.get(&None).cloned().unwrap_or_default();
    let mut nodes: Vec<Value> = roots
        .iter()
        .filter_map(|name| node(name, account, &replayed, &children, &bots, &settings, &open, &states, &mut seen))
        .collect();
    // A cycle of parents leads to no root: each space left out becomes one, so all appear.
    for name in spaces.keys() {
        if !seen.contains(name) {
            nodes.extend(node(name, account, &replayed, &children, &bots, &settings, &open, &states, &mut seen));
        }
    }
    let general = arcula_core::laws::Tree::new(spaces, Some(state.runtime.config.general_space.as_str())).general;
    Json(json!({ "tree": nodes, "general": general })).into_response()
}

/// Order of the three memory roots: Perso, Travail, Assistants. Other folders keep alphabetical order.
fn root_rank(name: &str, general: &str) -> u8 {
    if name == "perso" {
        0
    } else if name == "travail" {
        1
    } else if name == general {
        2
    } else {
        3
    }
}

/// `GET /api/bots/v1/spaces/{id}/former`: for a retired folder of this account, its label and
/// its former parent when that parent is still live. Any other folder answers `not_found`.
pub async fn former(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
) -> Response {
    let (_, replayed) = match memory(&state, &identity) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let spaces = visible(&replayed, account);
    if spaces.contains_key(&id) || !replayed.is_retired(account, &id) {
        return no_space();
    }
    let info = replayed.spaces.get(&(account.to_string(), id.clone()));
    let parent = info
        .and_then(|space| space.parent.clone())
        .filter(|parent| spaces.contains_key(parent))
        .map(|parent| json!({ "id": parent, "label": label_of(&replayed, account, &parent) }));
    let label = info
        .and_then(|space| space.label.clone())
        .filter(|label| !label.trim().is_empty())
        .unwrap_or(id);
    Json(json!({ "retired": true, "label": label, "parent": parent })).into_response()
}

/// The state of each bot for the tree: `working` (a run is queued or running), `waiting` (an
/// approval waits for the owner), `error` (its latest run failed), otherwise absent (idle).
fn bot_states(store: &arcula_core::Store, account: &str) -> BTreeMap<String, &'static str> {
    let mut states = BTreeMap::new();
    for (space, run) in store.bot_last_run_states(account).unwrap_or_default() {
        match run.as_str() {
            "queued" | "running" => states.insert(space, "working"),
            "failed" => states.insert(space, "error"),
            _ => None,
        };
    }
    let now = arcula_core::now();
    for row in store.bot_pending_approvals(account, 500).unwrap_or_default() {
        let expired = serde_json::from_str::<Value>(&row.widget)
            .ok()
            .and_then(|widget| widget.get("expires").and_then(Value::as_i64))
            .is_some_and(|expires| expires < now);
        if !expired && states.get(&row.space) != Some(&"working") {
            states.insert(row.space, "waiting");
        }
    }
    states
}

#[allow(clippy::too_many_arguments)]
fn node(
    name: &str,
    account: &str,
    memory: &Memory,
    children: &BTreeMap<Option<String>, Vec<String>>,
    bots: &BTreeMap<String, BotRow>,
    settings: &BTreeMap<String, SettingsRow>,
    open: &BTreeMap<String, usize>,
    states: &BTreeMap<String, &'static str>,
    seen: &mut BTreeSet<String>,
) -> Option<Value> {
    // A loop in the parent links would otherwise never end.
    if !seen.insert(name.to_string()) {
        return None;
    }
    let has_bot = bots.get(name).is_some_and(|bot| bot.retired_at.is_none());
    let setting = settings.get(name);
    let kids: Vec<Value> = children
        .get(&Some(name.to_string()))
        .into_iter()
        .flatten()
        .filter_map(|child| node(child, account, memory, children, bots, settings, open, states, seen))
        .collect();
    let tickets_open: u64 = open.get(name).copied().unwrap_or(0) as u64
        + kids.iter().filter_map(|kid| kid["tickets_open"].as_u64()).sum::<u64>();
    Some(json!({
        "id": name,
        "label": label_of(memory, account, name),
        "has_bot": has_bot,
        "provider": setting.and_then(|s| s.provider.clone()),
        "model": setting.and_then(|s| s.model.clone()),
        // Not stored yet: templates (#219) come later.
        "template": Value::Null,
        "tickets_open": tickets_open,
        // working | waiting | error | idle, for the dot of the tree row.
        "state": states.get(name).copied().unwrap_or("idle"),
        "children": kids,
    }))
}

#[derive(Deserialize)]
pub struct PageQuery {
    before: Option<String>,
    limit: Option<String>,
}

/// `GET /api/bots/v1/spaces/{id}/messages?before=<cursor>&limit=<n>`
pub async fn messages(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let before = match query.before.as_deref() {
        None | Some("") => None,
        Some(cursor) => match cursor.parse::<i64>() {
            Ok(value) if value > 0 => Some(value),
            _ => return bad_field("before", "The cursor is not one this server issued."),
        },
    };
    let limit = match query.limit.as_deref() {
        None | Some("") => DEFAULT_PAGE,
        Some(text) => match text.parse::<usize>() {
            Ok(value) if (1..=MAX_PAGE).contains(&value) => value,
            _ => return bad_field("limit", &format!("The limit is between 1 and {MAX_PAGE}.")),
        },
    };
    let (store, replayed) = match memory(&state, &identity) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    if !visible(&replayed, account).contains_key(&id) {
        return no_space();
    }
    // One more than asked, to know whether an older page exists.
    let Ok(mut rows) = store.bot_messages_before(account, &id, before, limit + 1) else {
        return unavailable();
    };
    let more = rows.len() > limit;
    rows.truncate(limit);
    rows.reverse();
    let next_before = if more { rows.first().map(|row| Value::String(row.id.to_string())) } else { None };
    let messages: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            let mut message = json!({
                "id": row.id.to_string(),
                "role": row.role,
                "text": row.content,
                "at": row.created_at,
            });
            // The table guarantees valid JSON; an empty list is not worth sending.
            if let Ok(Value::Array(events)) = serde_json::from_str::<Value>(&row.events) {
                if !events.is_empty() {
                    message["events"] = Value::Array(events);
                }
            }
            message
        })
        .collect();
    Json(json!({ "messages": messages, "next_before": next_before.unwrap_or(Value::Null) })).into_response()
}

pub(super) fn bad_field(field: &str, message: &str) -> Response {
    let body = json!({ "error": { "code": "invalid", "message": message, "field": field } });
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

/// `GET /api/bots/v1/spaces/{id}/config`: the settings of the bot of a space, read only.
pub async fn config(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
) -> Response {
    let (store, replayed) = match memory(&state, &identity) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let spaces = visible(&replayed, account);
    if !spaces.contains_key(&id) {
        return no_space();
    }
    let (Ok(bots), Ok(settings)) = (store.bots_of(account), store.bot_settings_of(account)) else {
        return unavailable();
    };
    let own = settings.get(&id);
    let bot = bots.get(&id).filter(|bot| bot.retired_at.is_none());
    // Instructions from the root down to the space. A bot that does not inherit
    // cuts the chain at itself. This is the raw chain; the prompt builder is #206.
    let mut chain = vec![id.clone()];
    let mut visited: BTreeSet<String> = chain.iter().cloned().collect();
    let mut current = id.clone();
    while bots.get(&current).is_some_and(|b| b.retired_at.is_none() && b.inherits) {
        let Some(parent) = spaces.get(&current).cloned().flatten() else { break };
        if !spaces.contains_key(&parent) || !visited.insert(parent.clone()) {
            break;
        }
        chain.push(parent.clone());
        current = parent;
    }
    chain.reverse();
    let instructions: Vec<Value> = chain
        .iter()
        .map(|space| {
            let text = bots
                .get(space)
                .filter(|b| b.retired_at.is_none())
                .map(|b| b.instructions.clone())
                .unwrap_or_default();
            json!({ "space": space, "label": label_of(&replayed, account, space), "text": text })
        })
        .collect();
    Json(json!({
        "has_bot": bot.is_some(),
        "inherits": bot.map(|b| b.inherits),
        "provider": own.and_then(|s| s.provider.clone()),
        "model": own.and_then(|s| s.model.clone()),
        "effort": own.and_then(|s| s.effort.clone()),
        "context_tokens": own.and_then(|s| s.context_tokens),
        "budget_tokens": own.and_then(|s| s.budget_tokens),
        // Not stored yet (#219, #215): present so the shape does not change later.
        "template": Value::Null,
        "repo_url": Value::Null,
        "key_ref": Value::Null,
        "instructions": instructions,
    }))
    .into_response()
}

/// `POST /api/bots/v1/spaces/{id}/terminal`: no terminal exists yet (#221).
pub async fn terminal(Extension(_identity): Extension<Identity>) -> Response {
    Json(json!({ "available": false, "reason": "Terminals are not available on this server." })).into_response()
}

/// Any other path under the API.
pub async fn unknown(Extension(_identity): Extension<Identity>) -> Response {
    error(StatusCode::NOT_FOUND, "not_found", "Unknown route.")
}
