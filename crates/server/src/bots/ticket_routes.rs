// SPDX-License-Identifier: AGPL-3.0-only
//! Ticket routes of the bots API, under `/api/bots/v1/spaces/{space}/tickets` (#216).
//!
//! They run behind the guard of [`super::web`] (credential, origin, CSRF) like every other
//! route. The caller is the person of the account, shown the tickets of the space and
//! of the spaces below it; the perimeter is the one of the chat. A space of another
//! account, a retired one and an unknown one answer `404`, like a ticket outside the subtree.

use arcula_core::tickets::{Actor, Extras};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;

use super::api::{no_space, unavailable, visible};
use super::auth::Identity;
use super::perimeter::Tree;
use super::tickets::{ticket_json, Ctx, DateArgs, Failure};
use super::web::BotsState;

/// Largest request body, in bytes.
const MAX_BODY: usize = 16 * 1024;

fn fail(failure: Failure) -> Response {
    let status = StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(failure.body())).into_response()
}

/// The memory of the account and the perimeter tree, for a space that exists.
fn open(state: &BotsState, identity: &Identity, space: &str) -> Result<(arcula_core::Store, Tree), Response> {
    let store = state.app.memory(&identity.account).ok_or_else(unavailable)?;
    let replayed = store.state().map_err(|_| unavailable())?;
    let spaces = visible(&replayed, &identity.account);
    if !spaces.contains_key(space) {
        return Err(no_space());
    }
    Ok((store, Tree::new(&spaces)))
}

fn body<T: for<'de> Deserialize<'de>>(bytes: &Bytes) -> Result<T, Failure> {
    if bytes.len() > MAX_BODY {
        return Err(Failure { status: 413, ..Failure::invalid("body", "The request is too large.") });
    }
    let bytes: &[u8] = if bytes.is_empty() { b"{}" } else { bytes };
    serde_json::from_slice(bytes).map_err(|_| Failure::invalid("body", "The request body is not the expected JSON."))
}

macro_rules! context {
    ($state:expr, $identity:expr, $space:expr, $store:ident, $tree:ident, $ctx:ident) => {
        let ($store, $tree) = match open(&$state, &$identity, &$space) {
            Ok(found) => found,
            Err(response) => return response,
        };
        let $ctx = Ctx {
            store: &$store,
            tree: &$tree,
            account: &$identity.account,
            root: &$space,
            actor: Actor::Person($identity.account.clone()),
            run: None,
            parent: None,
        };
    };
}

#[derive(Deserialize)]
pub struct ListQuery {
    include_done: Option<String>,
}

/// `GET spaces/{space}/tickets?include_done=1`
pub async fn list(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    Query(query): Query<ListQuery>,
) -> Response {
    context!(state, identity, space, store, tree, ctx);
    let include_done = matches!(query.include_done.as_deref(), Some("1" | "true"));
    match ctx.list(None, include_done) {
        Ok(tickets) => Json(json!({ "tickets": tickets.iter().map(ticket_json).collect::<Vec<_>>() })).into_response(),
        Err(failure) => fail(failure),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    title: String,
    body: Option<String>,
    parent: Option<String>,
    /// A space of the subtree; the space of the route when absent.
    space: Option<String>,
    /// 0 to 9; above 0 the ticket is on the shared todo of the domain.
    priority: Option<i64>,
    /// Optional period: `YYYY-MM-DD`, or null.
    start_date: Option<serde_json::Value>,
    due_date: Option<serde_json::Value>,
}

/// `POST spaces/{space}/tickets`
pub async fn create(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    bytes: Bytes,
) -> Response {
    context!(state, identity, space, store, tree, ctx);
    let input: Create = match body(&bytes) {
        Ok(input) => input,
        Err(failure) => return fail(failure),
    };
    let dates = match DateArgs::from_values(&input.start_date, &input.due_date) {
        Ok(dates) => dates,
        Err(failure) => return fail(failure),
    };
    match ctx.create_dated(input.space.as_deref(), &input.title, input.body.as_deref().unwrap_or(""), input.parent.as_deref(), input.priority.unwrap_or(0), dates.dates()) {
        Ok(ticket) => (StatusCode::CREATED, Json(json!({ "ticket": ticket_json(&ticket) }))).into_response(),
        Err(failure) => fail(failure),
    }
}

/// Distinguishes an absent field (`None`) from a field present as JSON null (`Some(Null)`).
fn present<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    <serde_json::Value as Deserialize>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    title: Option<String>,
    body: Option<String>,
    priority: Option<i64>,
    #[serde(default, deserialize_with = "present")]
    start_date: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "present")]
    due_date: Option<serde_json::Value>,
    expected_version: Option<i64>,
}

/// `PATCH spaces/{space}/tickets/{ticket}`: only the fields present change (title, body,
/// priority, start_date, due_date). Dates accept `YYYY-MM-DD`, and null or "" to clear them.
pub async fn update(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    context!(state, identity, space, store, tree, ctx);
    let input: Update = match body(&bytes) {
        Ok(input) => input,
        Err(failure) => return fail(failure),
    };
    let dates = match DateArgs::from_values(&input.start_date, &input.due_date) {
        Ok(dates) => dates,
        Err(failure) => return fail(failure),
    };
    match ctx.update(&id, input.title.as_deref(), input.body.as_deref(), input.priority, dates.dates(), input.expected_version) {
        Ok(ticket) => Json(json!({ "ticket": ticket_json(&ticket) })).into_response(),
        Err(failure) => fail(failure),
    }
}

/// `GET spaces/{space}/tickets/{ticket}`: the ticket with its comments and its journal.
pub async fn get(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
) -> Response {
    context!(state, identity, space, store, tree, ctx);
    match ctx.get(&id) {
        Ok(detail) => Json(json!({
            "ticket": ticket_json(&detail.ticket),
            "journal": detail.journal.iter()
                .map(|e| json!({ "at": e.at, "actor": e.actor, "action": e.action, "detail": e.detail }))
                .collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(failure) => fail(failure),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Comment {
    text: String,
    expected_version: Option<i64>,
}

/// `POST spaces/{space}/tickets/{ticket}/comments`
pub async fn comment(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    context!(state, identity, space, store, tree, ctx);
    let input: Comment = match body(&bytes) {
        Ok(input) => input,
        Err(failure) => return fail(failure),
    };
    match ctx.comment(&id, &input.text, input.expected_version) {
        Ok(ticket) => (StatusCode::CREATED, Json(json!({ "ticket": ticket_json(&ticket) }))).into_response(),
        Err(failure) => fail(failure),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transition {
    state: String,
    expected_version: Option<i64>,
    question: Option<String>,
    waiting_on: Option<Vec<String>>,
    result: Option<String>,
}

/// `POST spaces/{space}/tickets/{ticket}/transition`
pub async fn transition(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    context!(state, identity, space, store, tree, ctx);
    let input: Transition = match body(&bytes) {
        Ok(input) => input,
        Err(failure) => return fail(failure),
    };
    // Every change of state says which version it was made from.
    let Some(expected) = input.expected_version else {
        return fail(Failure::invalid("expected_version", "expected_version is required."));
    };
    let waiting = input.waiting_on.unwrap_or_default();
    let extras = Extras { question: input.question.as_deref(), waiting_on: &waiting, result: input.result.as_deref() };
    match ctx.transition(&id, &input.state, expected, &extras) {
        Ok(ticket) => Json(json!({ "ticket": ticket_json(&ticket) })).into_response(),
        Err(failure) => fail(failure),
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Version {
    expected_version: Option<i64>,
}

/// `POST spaces/{space}/tickets/{ticket}/claim`: takes the lease, or renews the one already held.
pub async fn claim(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    context!(state, identity, space, store, tree, ctx);
    let input: Version = match body(&bytes) {
        Ok(input) => input,
        Err(failure) => return fail(failure),
    };
    match ctx.claim(&id, input.expected_version) {
        Ok(ticket) => Json(json!({ "ticket": ticket_json(&ticket) })).into_response(),
        Err(failure) => fail(failure),
    }
}

/// `POST spaces/{space}/tickets/{ticket}/release`
pub async fn release(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    context!(state, identity, space, store, tree, ctx);
    let input: Version = match body(&bytes) {
        Ok(input) => input,
        Err(failure) => return fail(failure),
    };
    match ctx.release(&id, input.expected_version) {
        Ok(ticket) => Json(json!({ "ticket": ticket_json(&ticket) })).into_response(),
        Err(failure) => fail(failure),
    }
}
