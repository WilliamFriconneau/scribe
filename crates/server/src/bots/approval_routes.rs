// SPDX-License-Identifier: AGPL-3.0-only
//! `GET /api/bots/v1/approvals`: every approval waiting for the owner, across folders.
//!
//! The answer to an approval still goes through the chat socket of its folder
//! (`widget_action`), so the perimeter, the journal and the follow-up turn are unchanged.

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{json, Value};

use super::api::{label_of, unavailable, visible};
use super::auth::Identity;
use super::web::BotsState;

/// Most approvals listed.
const LIMIT: usize = 200;

/// `{ "approvals": [{ space, label, message_id, at, widget }] }`, newest first. A widget whose
/// `expires` time has passed, and a folder that is retired or not the account's, are left out.
pub async fn list(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let account = identity.account.as_str();
    let Some(store) = state.app.memory(account) else { return unavailable() };
    let Ok(memory) = store.state() else { return unavailable() };
    let spaces = visible(&memory, account);
    let Ok(rows) = store.bot_pending_approvals(account, LIMIT) else { return unavailable() };
    let now = arcula_core::now();
    let approvals: Vec<Value> = rows
        .into_iter()
        .filter(|row| spaces.contains_key(&row.space))
        .filter_map(|row| {
            let widget: Value = serde_json::from_str(&row.widget).ok()?;
            if widget.get("expires").and_then(Value::as_i64).is_some_and(|expires| expires < now) {
                return None;
            }
            Some(json!({
                "space": row.space,
                "label": label_of(&memory, account, &row.space),
                "message_id": row.message_id.to_string(),
                "at": row.at,
                "widget": widget,
            }))
        })
        .collect();
    Json(json!({ "approvals": approvals })).into_response()
}
