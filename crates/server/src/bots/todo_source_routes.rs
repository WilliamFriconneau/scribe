// SPDX-License-Identifier: AGPL-3.0-only
//! The task source of a folder, under `/api/bots/v1/spaces/{space}/todo-source` (docs/ui/todo-proxy.md).
//!
//! `GET` answers `{ "source": null | "native" | "git" | "none", "repo": null | "owner/name" }`;
//! `null` means the folder has not chosen. `POST {source, repo?}` records the choice (`repo: ""` unlinks the repository). Both run behind
//! the guard of [`super::web`] (credential, origin, CSRF); a folder of another account or an unknown
//! one answers `404` like every space route.

use arcula_core::bots::todo_source::{valid_repo, SOURCES};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;

use super::api::{no_space, unavailable, visible};
use super::auth::Identity;
use super::web::{error, BotsState};

const MAX_BODY: usize = 4 * 1024;

fn open(state: &BotsState, identity: &Identity, space: &str) -> Result<arcula_core::Store, Response> {
    let store = state.app.memory(&identity.account).ok_or_else(unavailable)?;
    let replayed = store.state().map_err(|_| unavailable())?;
    if !visible(&replayed, &identity.account).contains_key(space) {
        return Err(no_space());
    }
    Ok(store)
}

/// `GET spaces/{space}/todo-source`
pub async fn read(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>) -> Response {
    let store = match open(&state, &identity, &space) {
        Ok(store) => store,
        Err(response) => return response,
    };
    match store.bot_todo_source(&identity.account, &space) {
        Ok(found) => Json(json!({
            "source": found.as_ref().map(|f| f.source.clone()),
            "repo": found.and_then(|f| f.repo),
        }))
        .into_response(),
        Err(_) => unavailable(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    source: String,
    repo: Option<String>,
}

/// `POST spaces/{space}/todo-source`
pub async fn write(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let store = match open(&state, &identity, &space) {
        Ok(store) => store,
        Err(response) => return response,
    };
    if bytes.len() > MAX_BODY {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The request is too large.");
    }
    let Ok(choice) = serde_json::from_slice::<Choice>(&bytes) else {
        return error(StatusCode::BAD_REQUEST, "invalid", "The request body is not the expected JSON.");
    };
    if !SOURCES.contains(&choice.source.as_str()) {
        return error(StatusCode::BAD_REQUEST, "invalid", "source must be native, git or none.");
    }
    // An empty repo unlinks the repository.
    if choice.repo.as_deref().is_some_and(|repo| !repo.is_empty() && !valid_repo(repo)) {
        return error(StatusCode::BAD_REQUEST, "invalid", "repo must look like owner/name, or be empty to unlink it.");
    }
    match store.bot_set_todo_source(&identity.account, &space, &choice.source, choice.repo.as_deref(), arcula_core::now()) {
        Ok(()) => Json(json!({ "source": choice.source, "repo": choice.repo.filter(|repo| !repo.is_empty()) })).into_response(),
        Err(_) => unavailable(),
    }
}
