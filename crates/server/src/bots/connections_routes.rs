// SPDX-License-Identifier: AGPL-3.0-only
//! `/api/bots/v1/connections`: the Connections map as data, for the Scribe 2 interface.
//!
//! The map is built by `crate::connections::gather` (the same model the previous Connections page
//! draws as HTML): the account's API keys and authorised assistants on the client side, the
//! storages, model providers and MCP servers on the source side. This route only serialises that
//! model, and revokes a key or an authorised assistant by the node id the model gave. No secret is
//! ever part of the model: a key shows its label, scope, dates and status.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::bots::auth::Identity;
use crate::bots::web::{error, BotsState};
use crate::connections::{gather, safe_id, Node, NodeKind, Side};
use crate::i18n::Language;

pub fn mount(router: Router<BotsState>) -> Router<BotsState> {
    router
        .route("/api/bots/v1/connections", get(list))
        .route("/api/bots/v1/connections/{node}/revoke", post(revoke))
}

#[derive(Deserialize, Default)]
struct LangQuery {
    lang: Option<String>,
}

fn language_of(headers: &HeaderMap, query: &LangQuery) -> Language {
    match query.lang.as_deref() {
        Some("en") => Language::English,
        Some("fr") => Language::French,
        _ => Language::negotiate(headers),
    }
}

fn kind_id(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Key => "key",
        NodeKind::Assistant => "assistant",
        NodeKind::Storage => "storage",
        NodeKind::Markdown => "markdown",
        NodeKind::Provider => "provider",
        NodeKind::Mcp => "mcp",
    }
}

/// One node of the map. `revocable` says whether `POST .../revoke` applies to it.
fn node_json(node: &Node) -> Value {
    let revocable = matches!(node.kind, NodeKind::Key | NodeKind::Assistant) && node.status.id() != "revoked";
    json!({
        "id": node.id,
        "side": if node.side == Side::Sources { "sources" } else { "clients" },
        "kind": kind_id(node.kind),
        "label": node.label,
        "status": node.status.id(),
        "scope": node.scope,
        "last_use": node.last_use,
        "expires": node.expires,
        "created": node.created,
        "expired": node.expired,
        "facts": node.facts.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect::<Vec<_>>(),
        "revocable": revocable,
        // The raw registry id of an MCP server, for the `mcp-servers` routes.
        "mcp_id": Value::Null,
    })
}

async fn list(State(state): State<BotsState>, Extension(identity): Extension<Identity>, headers: HeaderMap, Query(q): Query<LangQuery>) -> Response {
    let language = language_of(&headers, &q);
    let app = state.app.clone();
    let account = identity.account.clone();
    let model = tokio::task::spawn_blocking(move || gather(&app, &account, language)).await;
    let Ok(model) = model else { return error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The connections are not available.") };
    let mut nodes: Vec<Value> = model.nodes.iter().map(node_json).collect();
    // Give each MCP node its registry id, so the interface can call the `mcp-servers` routes.
    if let Some(store) = state.app.memory(&identity.account) {
        let rows = store.mcp_servers_of(&identity.account).unwrap_or_default();
        for node in nodes.iter_mut() {
            if node["kind"] == "mcp" {
                let wanted = node["id"].as_str().unwrap_or_default().to_string();
                if let Some(row) = rows.iter().find(|row| safe_id("mcp", &row.id) == wanted) {
                    node["mcp_id"] = json!(row.id);
                }
            }
        }
    }
    Json(json!({ "nodes": nodes, "mcp_enabled": model.mcp_enabled })).into_response()
}

async fn revoke(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(node): Path<String>) -> Response {
    let account = identity.account.clone();
    let not_found = || error(StatusCode::NOT_FOUND, "not_found", "No such connection.");
    if node.starts_with("key-") {
        let Ok(mut store) = state.app.store.lock() else { return error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The store is busy.") };
        let keys = store.list_keys(&account).unwrap_or_default();
        let Some(key) = keys.iter().find(|key| safe_id("key", &key.key_id) == node) else { return not_found() };
        if key.revoked_at.is_some() {
            return error(StatusCode::CONFLICT, "revoked", "This key is already revoked.");
        }
        // Never lock the owner out: the last active administration key stays.
        if key.scope == "admin" && store.active_admin_keys(&account).unwrap_or(0) <= 1 {
            return error(StatusCode::CONFLICT, "last_admin_key", "The last active administration key cannot be revoked. Create another one first.");
        }
        let key_id = key.key_id.clone();
        if !store.revoke_key_id(&account, &key_id).unwrap_or(false) {
            return not_found();
        }
        let _ = store.append(&account, "account", arcula_core::EventKind::KeyRevoked, "bots", json!({ "key_id": key_id }));
        return Json(json!({ "ok": true })).into_response();
    }
    if node.starts_with("app-") {
        let grants = crate::assistants::grants(&state.app, &account);
        let Some(grant) = grants.iter().find(|grant| safe_id("app", &grant.client_id) == node) else { return not_found() };
        let client = grant.client_id.clone();
        let Ok(mut store) = state.app.store.lock() else { return error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The store is busy.") };
        let _ = store.oauth_revoke_client(&account, &client);
        return Json(json!({ "ok": true })).into_response();
    }
    not_found()
}
