// SPDX-License-Identifier: AGPL-3.0-only
//! Routes of the tree view: which assistant each folder runs on, and how to change it.
//!
//! * `GET overview` answers, for every live folder, its own binding (the provider, model and
//!   effort of its settings row), the binding it resolves to (its own, else the nearest bound
//!   ancestor, see [`super::binding`]), how many laws apply to it and how many tickets are open
//!   in it. One call draws the whole diagram, whatever the number of folders.
//! * `POST spaces/{id}/binding` binds a folder; `POST spaces/{id}/binding/clear` removes its own
//!   binding so that it follows its ancestors again. Both use the functions of the command line
//!   (`admin::bind`, `admin::unbind`), so a row written here is the same as one written there.
//!
//! The routes run behind the guard of [`super::web`] (credential, origin, CSRF). No secret is read
//! or returned: a binding only names a provider of the registry.

use std::collections::BTreeMap;

use arcula_core::bots::read::SettingsRow;
use arcula_core::laws::{self, Budget};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::admin;
use super::api::{no_space, unavailable, visible};
use super::auth::Identity;
use super::binding;
use super::perimeter::Tree as Perimeter;
use super::web::{error, BotsState};

const MAX_BODY: usize = 4 * 1024;

#[derive(Deserialize)]
struct BindBody {
    provider: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
}

fn own_json(row: Option<&SettingsRow>) -> Value {
    match row.filter(|row| {
        row.provider
            .as_deref()
            .is_some_and(|p| !p.is_empty() && p != binding::DEMO)
    }) {
        Some(row) => json!({ "provider": row.provider, "model": row.model, "effort": row.effort }),
        None => Value::Null,
    }
}

/// `GET overview`
pub async fn overview(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
) -> Response {
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    let Ok(replayed) = store.state() else {
        return unavailable();
    };
    let account = identity.account.as_str();
    let spaces = visible(&replayed, account);
    let (Ok(settings), Ok(open)) = (
        store.bot_settings_of(account),
        store.ticket_open_counts(account),
    ) else {
        return unavailable();
    };
    let perimeter = Perimeter::new(&spaces);
    let law_tree = laws::Tree::new(
        spaces.clone(),
        Some(state.runtime.config.general_space.as_str()),
    );
    let mut out: BTreeMap<&str, Value> = BTreeMap::new();
    for name in spaces.keys() {
        let effective = binding::resolve(&perimeter, &settings, name).map(|b| {
            json!({ "provider": b.provider, "model": b.model, "effort": b.effort, "from": b.from })
        });
        let law_count = laws::effective(&replayed, account, &law_tree, name, Budget::default())
            .laws
            .len();
        out.insert(
            name,
            json!({
                "own": own_json(settings.get(name)),
                "effective": effective,
                "laws": law_count,
                "tickets_open": open.get(name).copied().unwrap_or(0),
            }),
        );
    }
    Json(json!({ "spaces": out })).into_response()
}

fn parse<T: for<'de> Deserialize<'de>>(bytes: &Bytes) -> Result<T, Response> {
    if bytes.len() > MAX_BODY {
        return Err(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "The request is too large.",
        ));
    }
    serde_json::from_slice(bytes).map_err(|_| {
        error(
            StatusCode::BAD_REQUEST,
            "invalid",
            "The request body is not the expected JSON.",
        )
    })
}

fn refused(message: &str) -> Response {
    let body = json!({ "error": { "code": "invalid", "message": message } });
    (StatusCode::UNPROCESSABLE_ENTITY, Json(body)).into_response()
}

fn trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// `POST spaces/{id}/binding` with `{ "provider", "model"?, "effort"? }`
pub async fn bind(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body: BindBody = match parse(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    let Ok(replayed) = store.state() else {
        return unavailable();
    };
    if !visible(&replayed, &identity.account).contains_key(&id) {
        return no_space();
    }
    let (model, effort) = (trimmed(body.model), trimmed(body.effort));
    match admin::bind(
        &store,
        &identity.account,
        &id,
        body.provider.trim(),
        model.as_deref(),
        effort.as_deref(),
        arcula_core::now(),
    ) {
        Ok(binding) => {
            tracing::info!(account = %identity.account, space = %id, provider = %body.provider.trim(), "folder bound");
            Json(json!({ "binding": binding })).into_response()
        }
        Err(message) => refused(&message),
    }
}

/// `POST spaces/{id}/binding/clear`
pub async fn clear(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
) -> Response {
    let Some(store) = state.app.memory(&identity.account) else {
        return unavailable();
    };
    let Ok(replayed) = store.state() else {
        return unavailable();
    };
    if !visible(&replayed, &identity.account).contains_key(&id) {
        return no_space();
    }
    match admin::unbind(&store, &identity.account, &id, arcula_core::now()) {
        Ok(result) => Json(result).into_response(),
        Err(message) => refused(&message),
    }
}
