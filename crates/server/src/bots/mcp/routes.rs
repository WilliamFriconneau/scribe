// SPDX-License-Identifier: AGPL-3.0-only
//! `/api/bots/v1/mcp-servers`: the registry of MCP servers (#265, registry half of #270).
//!
//! The routes run behind the guard of the bots router (credential, origin, CSRF), and every
//! statement is keyed by the account of the caller, so a server or a space of another account
//! is indistinguishable from one that does not exist. Secret values go in and never come out:
//! a response names a secret and says it is set, nothing more.

use std::collections::BTreeMap;

use arcula_core::bots::mcp::{GrantRow, ServerRow, ToolRow, CLIENT_BOTS};
use arcula_core::Store;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::client::McpError;
use super::grants::{self, Refusal};
use super::manager::{self, Resolved};
use super::redact::{Redactor, MIN_SECRET_LEN};
use super::secrets;
use crate::bots::api::{bad_field, no_space, unavailable, visible};
use crate::bots::auth::Identity;
use crate::bots::perimeter::Tree;
use crate::bots::web::{error, BotsState};

const MAX_BODY: usize = 64 * 1024;
const MAX_SERVERS: usize = 100;
const MAX_PAIRS: usize = 64;

pub fn mount(router: Router<BotsState>) -> Router<BotsState> {
    router
        .route("/api/bots/v1/mcp-servers", get(list).post(create))
        .route("/api/bots/v1/mcp-servers/test", post(test_draft))
        .route("/api/bots/v1/mcp-servers/{id}", get(show).patch(update).delete(remove))
        .route("/api/bots/v1/mcp-servers/{id}/test", post(test_saved))
        .route("/api/bots/v1/mcp-servers/{id}/tools", get(tools))
        .route("/api/bots/v1/mcp-servers/{id}/tools/{name}", patch(tool_enable))
        .route("/api/bots/v1/mcp-servers/{id}/grants", get(grants_of))
        .route("/api/bots/v1/mcp-servers/{id}/grants/{space}", put(grant_put).delete(grant_delete))
        .route("/api/bots/v1/mcp-servers/{id}/calls", get(calls))
}

// ---- request shapes --------------------------------------------------------------------------

#[derive(Deserialize, Default, Clone)]
struct Pair {
    name: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    secret: bool,
}

#[derive(Deserialize, Default)]
struct ServerBody {
    #[serde(default)]
    name: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    env: Vec<Pair>,
    #[serde(default)]
    headers: Vec<Pair>,
    #[serde(default)]
    connect_timeout_ms: Option<u64>,
    #[serde(default)]
    call_timeout_ms: Option<u64>,
    #[serde(default)]
    max_output_bytes: Option<u64>,
    #[serde(default)]
    net_ports: Vec<u16>,
    #[serde(default)]
    read_paths: Vec<String>,
    #[serde(default)]
    enabled: Option<bool>,
    /// A draft test of a stored server: the secrets left empty are taken from it.
    #[serde(default)]
    id: Option<String>,
}

struct Invalid {
    field: &'static str,
    message: String,
}

fn invalid(field: &'static str, message: impl Into<String>) -> Invalid {
    Invalid { field, message: message.into() }
}

fn fail(failure: Invalid) -> Response {
    bad_field(failure.field, &failure.message)
}

fn parse<T: for<'de> Deserialize<'de>>(bytes: &Bytes) -> Result<T, Response> {
    if bytes.len() > MAX_BODY {
        return Err(error(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The request is too large."));
    }
    let bytes: &[u8] = if bytes.is_empty() { b"{}" } else { bytes };
    serde_json::from_slice(bytes).map_err(|_| bad_field("body", "The request body is not the expected JSON."))
}

fn plain_text(value: &str, max: usize) -> bool {
    value.len() <= max && !value.contains('\0')
}

fn env_name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 100
        && !name.starts_with("LD_")
        && !name.starts_with("DYLD_")
}

fn header_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "host" | "content-length" | "transfer-encoding" | "connection" | "content-type" | "accept" | "mcp-session-id" | "mcp-protocol-version"
        )
}

/// A checked body: the row to store and the secrets with a value to seal.
struct Valid {
    row: ServerRow,
    /// `(kind, name, value)`; the value is `None` when an existing secret is kept.
    secrets: Vec<(&'static str, String, Option<String>)>,
}

fn validate(body: &ServerBody, account: &str, id: &str, now: i64) -> Result<Valid, Invalid> {
    let name = body.name.trim();
    if name.is_empty() || name.len() > 64 || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
        return Err(invalid("name", "The name is 1 to 64 characters: letters, digits, `_`, `-` or `.`."));
    }
    let kind = match body.kind.as_str() {
        "stdio" | "http" => body.kind.clone(),
        _ => return Err(invalid("type", "The type is `stdio` or `http`.")),
    };
    if kind == "stdio" {
        if body.command.trim().is_empty() || !plain_text(&body.command, 500) || body.command.contains('\n') {
            return Err(invalid("command", "The command is required (up to 500 characters)."));
        }
    } else {
        let parsed = url::Url::parse(body.url.trim()).map_err(|_| invalid("url", "The address is not a valid URL."))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(invalid("url", "The address must start with http:// or https://."));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(invalid("url", "Do not put credentials in the address: use a secret header."));
        }
        if parsed.fragment().is_some() || body.url.len() > 2000 {
            return Err(invalid("url", "The address has a fragment or is too long."));
        }
    }
    if body.args.len() > 64 || body.args.iter().any(|arg| !plain_text(arg, 2000)) {
        return Err(invalid("args", "At most 64 arguments of 2000 characters."));
    }
    if !plain_text(&body.cwd, 1000) || (!body.cwd.is_empty() && !std::path::Path::new(&body.cwd).is_absolute()) {
        return Err(invalid("cwd", "The working directory must be an absolute path."));
    }
    if body.read_paths.len() > 16
        || body.read_paths.iter().any(|path| !plain_text(path, 1000) || !std::path::Path::new(path).is_absolute() || path.split('/').any(|part| part == ".."))
    {
        return Err(invalid("read_paths", "Read-only paths are absolute, without `..` (at most 16)."));
    }
    if body.net_ports.len() > 16 || body.net_ports.contains(&0) {
        return Err(invalid("net_ports", "Allowed TCP ports: 1 to 65535, at most 16."));
    }
    let connect = body.connect_timeout_ms.unwrap_or(10_000);
    let call = body.call_timeout_ms.unwrap_or(30_000);
    let cap = body.max_output_bytes.unwrap_or(65_536);
    if !(1_000..=120_000).contains(&connect) {
        return Err(invalid("connect_timeout_ms", "The connection timeout is between 1 and 120 seconds."));
    }
    if !(1_000..=300_000).contains(&call) {
        return Err(invalid("call_timeout_ms", "The call timeout is between 1 and 300 seconds."));
    }
    if !(1_024..=1_048_576).contains(&cap) {
        return Err(invalid("max_output_bytes", "The output cap is between 1 KiB and 1 MiB."));
    }
    let mut env_plain = BTreeMap::new();
    let mut headers_plain = BTreeMap::new();
    let mut secret_list: Vec<(&'static str, String, Option<String>)> = Vec::new();
    for (field, kind_name, pairs, ok) in [
        ("env", "env", &body.env, env_name_ok as fn(&str) -> bool),
        ("headers", "header", &body.headers, header_name_ok as fn(&str) -> bool),
    ] {
        if pairs.len() > MAX_PAIRS {
            return Err(invalid(field, "Too many entries."));
        }
        let mut seen: Vec<String> = Vec::new();
        for pair in pairs {
            let name = pair.name.trim();
            if !ok(name) {
                return Err(invalid(field, format!("`{}` is not an acceptable name.", name.chars().take(40).collect::<String>())));
            }
            let key = if field == "headers" { name.to_ascii_lowercase() } else { name.to_string() };
            if seen.contains(&key) {
                return Err(invalid(field, format!("`{name}` appears twice.")));
            }
            seen.push(key);
            let value = pair.value.clone().unwrap_or_default();
            if !plain_text(&value, 8192) || value.contains('\n') || value.contains('\r') {
                return Err(invalid(field, format!("The value of `{name}` is too long or has a line break.")));
            }
            if pair.secret {
                if value.is_empty() {
                    secret_list.push((if kind_name == "env" { "env" } else { "header" }, name.to_string(), None));
                } else if value.len() < MIN_SECRET_LEN {
                    return Err(invalid(field, format!("The secret `{name}` is too short to be a secret (at least {MIN_SECRET_LEN} characters).")));
                } else {
                    secret_list.push((if kind_name == "env" { "env" } else { "header" }, name.to_string(), Some(value)));
                }
            } else if kind_name == "env" {
                env_plain.insert(name.to_string(), value);
            } else {
                headers_plain.insert(name.to_string(), value);
            }
        }
    }
    Ok(Valid {
        row: ServerRow {
            id: id.to_string(),
            account: account.to_string(),
            name: name.to_string(),
            kind,
            command: body.command.trim().to_string(),
            args: body.args.clone(),
            cwd: body.cwd.trim().to_string(),
            url: body.url.trim().to_string(),
            env_plain,
            headers_plain,
            net_ports: body.net_ports.clone(),
            read_paths: body.read_paths.clone(),
            connect_timeout_ms: connect,
            call_timeout_ms: call,
            max_output_bytes: cap,
            enabled: body.enabled.unwrap_or(true),
            status: "unknown".into(),
            status_detail: String::new(),
            tool_count: 0,
            last_test_at: None,
            created_at: now,
            updated_at: now,
        },
        secrets: secret_list,
    })
}

// ---- views -----------------------------------------------------------------------------------

fn status_of(row: &ServerRow) -> &str {
    if !row.enabled {
        "disabled"
    } else {
        &row.status
    }
}

fn server_view(store: &Store, row: &ServerRow) -> Value {
    let secrets: Vec<(String, String)> = store.mcp_secret_names(&row.account, &row.id).unwrap_or_default();
    let pairs = |kind: &str, plain: &BTreeMap<String, String>| -> Vec<Value> {
        let mut list: Vec<Value> = plain.iter().map(|(name, value)| json!({ "name": name, "value": value, "secret": false })).collect();
        list.extend(secrets.iter().filter(|(k, _)| k == kind).map(|(_, name)| json!({ "name": name, "secret": true, "set": true })));
        list
    };
    json!({
        "id": row.id,
        "name": row.name,
        "type": row.kind,
        "command": row.command,
        "args": row.args,
        "cwd": row.cwd,
        "url": row.url,
        "env": pairs("env", &row.env_plain),
        "headers": pairs("header", &row.headers_plain),
        "connect_timeout_ms": row.connect_timeout_ms,
        "call_timeout_ms": row.call_timeout_ms,
        "max_output_bytes": row.max_output_bytes,
        "net_ports": row.net_ports,
        "read_paths": row.read_paths,
        "enabled": row.enabled,
        "status": status_of(row),
        "status_detail": row.status_detail,
        "tool_count": row.tool_count,
        "last_test_at": row.last_test_at,
        "created_at": row.created_at,
        "updated_at": row.updated_at,
    })
}

fn tool_view(tool: &ToolRow, redactor: &Redactor) -> Value {
    json!({
        "name": tool.name,
        "description": redactor.redact(&tool.description),
        "read_only": tool.read_only,
        "enabled": tool.enabled,
        // The reason a tool is off by default, shown next to its switch.
        "class": if tool.read_only { "read" } else { "write" },
    })
}

fn open_store(state: &BotsState, identity: &Identity) -> Result<Store, Response> {
    state.app.memory(&identity.account).ok_or_else(unavailable)
}

fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "not_found", "Unknown server.")
}

fn server_of(store: &Store, identity: &Identity, id: &str) -> Result<ServerRow, Response> {
    match store.mcp_server_get(&identity.account, id) {
        Ok(Some(row)) => Ok(row),
        Ok(None) => Err(not_found()),
        Err(_) => Err(unavailable()),
    }
}

fn tree_of(store: &Store, account: &str) -> Result<Tree, Response> {
    let replayed = store.state().map_err(|_| unavailable())?;
    Ok(Tree::new(&visible(&replayed, account)))
}

fn database_encrypted(state: &BotsState, account: &str) -> bool {
    let path = state.app.accounts_dir.join(account).join("arcula.db");
    path.exists() && Store::is_encrypted(path)
}

// ---- handlers --------------------------------------------------------------------------------

async fn list(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let Ok(rows) = store.mcp_servers_of(&identity.account) else { return unavailable() };
    let servers: Vec<Value> = rows.iter().map(|row| server_view(&store, row)).collect();
    Json(json!({
        "servers": servers,
        "database_encrypted": database_encrypted(&state, &identity.account),
    }))
    .into_response()
}

async fn show(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    match server_of(&store, &identity, &id) {
        Ok(row) => Json(server_view(&store, &row)).into_response(),
        Err(response) => response,
    }
}

/// Seal and store the secrets of a valid body, and drop the ones that are no longer listed.
fn save_secrets(state: &BotsState, store: &Store, account: &str, valid: &Valid) -> Result<(), Response> {
    let existing = store.mcp_secret_names(account, &valid.row.id).map_err(|_| unavailable())?;
    let key = secrets::key_for(&state.app, account)
        .ok_or_else(|| error(StatusCode::LOCKED, "locked", "The account is locked: secrets cannot be stored now."))?;
    let now = arcula_core::now();
    let mut keep: Vec<(String, String)> = Vec::new();
    for (kind, name, value) in &valid.secrets {
        match value {
            Some(value) => {
                let sealed = secrets::seal(&key, account, &valid.row.id, kind, name, value)
                    .ok_or_else(|| error(StatusCode::INTERNAL_SERVER_ERROR, "seal", "The secret could not be sealed."))?;
                store.mcp_secret_put(account, &valid.row.id, kind, name, &sealed, now).map_err(|_| unavailable())?;
            }
            None => {
                if !existing.iter().any(|(k, n)| k == kind && n == name) {
                    return Err(bad_field(if *kind == "env" { "env" } else { "headers" }, &format!("The secret `{name}` needs a value.")));
                }
            }
        }
        keep.push((kind.to_string(), name.clone()));
    }
    store.mcp_secrets_retain(account, &valid.row.id, &keep).map_err(|_| unavailable())
}

async fn create(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let body: ServerBody = match parse(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    if store.mcp_servers_of(account).map(|list| list.len()).unwrap_or(0) >= MAX_SERVERS {
        return error(StatusCode::CONFLICT, "limit", "Too many servers are registered.");
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let valid = match validate(&body, account, &id, arcula_core::now()) {
        Ok(valid) => valid,
        Err(failure) => return fail(failure),
    };
    // A new server has no stored secret to keep.
    if valid.secrets.iter().any(|(_, _, value)| value.is_none()) {
        return bad_field("env", "A secret needs a value.");
    }
    if let Err(arcula_core::Error::Invalid(message)) = store.mcp_server_insert(&valid.row) {
        return error(StatusCode::CONFLICT, "exists", &message);
    }
    if let Err(response) = save_secrets(&state, &store, account, &valid) {
        let _ = store.mcp_server_delete(account, &id);
        return response;
    }
    match store.mcp_server_get(account, &id) {
        Ok(Some(row)) => (StatusCode::CREATED, Json(server_view(&store, &row))).into_response(),
        _ => unavailable(),
    }
}

async fn update(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>, bytes: Bytes) -> Response {
    let body: ServerBody = match parse(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let current = match server_of(&store, &identity, &id) {
        Ok(row) => row,
        Err(response) => return response,
    };
    let mut valid = match validate(&body, account, &id, arcula_core::now()) {
        Ok(valid) => valid,
        Err(failure) => return fail(failure),
    };
    valid.row.created_at = current.created_at;
    match store.mcp_server_update(&valid.row, arcula_core::now()) {
        Ok(true) => {}
        Ok(false) => return not_found(),
        Err(arcula_core::Error::Invalid(message)) => return error(StatusCode::CONFLICT, "exists", &message),
        Err(_) => return unavailable(),
    }
    if let Err(response) = save_secrets(&state, &store, account, &valid) {
        return response;
    }
    manager::manager().evict(account, &id).await;
    match store.mcp_server_get(account, &id) {
        Ok(Some(row)) => Json(server_view(&store, &row)).into_response(),
        _ => unavailable(),
    }
}

async fn remove(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    if let Err(response) = server_of(&store, &identity, &id) {
        return response;
    }
    match store.mcp_server_delete(&identity.account, &id) {
        Ok(_) => {
            manager::manager().evict(&identity.account, &id).await;
            Json(json!({ "deleted": true })).into_response()
        }
        Err(_) => unavailable(),
    }
}

/// A test outcome in the shape of the interface.
fn probe_json(resolved: &Resolved, outcome: Result<manager::Probe, McpError>, defaults: Option<&[ToolRow]>) -> Value {
    match outcome {
        Err(error) => json!({ "ok": false, "error": { "code": error.code, "message": error.message } }),
        Ok(found) => {
            let tools: Vec<Value> = found
                .tools
                .iter()
                .map(|tool| {
                    let stored = defaults.and_then(|list| list.iter().find(|row| row.name == tool.name));
                    json!({
                        "name": tool.name,
                        "description": resolved.redactor.redact(&tool.description.chars().take(400).collect::<String>()),
                        "read_only": tool.read_only,
                        "enabled": stored.map(|row| row.enabled).unwrap_or(tool.read_only),
                        "class": if tool.read_only { "read" } else { "write" },
                    })
                })
                .collect();
            json!({
                "ok": true,
                "millis": found.millis,
                "server": {
                    "name": resolved.redactor.redact(&found.info.server_name),
                    "version": resolved.redactor.redact(&found.info.server_version),
                    "protocol": found.info.protocol,
                },
                "tools": tools,
            })
        }
    }
}

async fn test_saved(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    let (row, resolved) = {
        let store = match open_store(&state, &identity) {
            Ok(store) => store,
            Err(response) => return response,
        };
        let row = match server_of(&store, &identity, &id) {
            Ok(row) => row,
            Err(response) => return response,
        };
        match Resolved::open(&state.app, &store, &identity.account, row.clone()) {
            Ok(resolved) => (row, resolved),
            Err(error) => {
                let body = json!({ "ok": false, "error": { "code": error.code, "message": error.message } });
                let _ = store.mcp_server_status(&identity.account, &id, "error", &error.message, row.tool_count, arcula_core::now());
                return Json(body).into_response();
            }
        }
    };
    let outcome = manager::test(&state.app, &resolved).await;
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let now = arcula_core::now();
    let body = match &outcome {
        Ok(found) => {
            let rows: Vec<ToolRow> = found
                .tools
                .iter()
                .map(|tool| ToolRow {
                    name: tool.name.clone(),
                    description: resolved.redactor.redact(&tool.description),
                    input_schema: resolved.redactor.redact(&tool.input_schema.to_string()),
                    read_only: tool.read_only,
                    enabled: tool.read_only,
                })
                .collect();
            let _ = store.mcp_tools_replace(account, &id, &rows);
            let _ = store.mcp_server_status(account, &id, "connected", "", rows.len() as u64, now);
            let stored = store.mcp_tools_of(account, &id).unwrap_or_default();
            probe_json(&resolved, outcome, Some(&stored))
        }
        Err(error) => {
            let _ = store.mcp_server_status(account, &id, "error", &format!("{}: {}", error.code, error.message), row.tool_count, now);
            probe_json(&resolved, outcome, None)
        }
    };
    Json(body).into_response()
}

/// Test a draft that is not stored yet (or a stored one with edits): connects for real, keeps
/// nothing. Secrets left empty are taken from the stored server named by `id`.
async fn test_draft(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let body: ServerBody = match parse(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let id = body.id.clone().unwrap_or_else(|| "draft".to_string());
    let valid = match validate(&body, account, &id, arcula_core::now()) {
        Ok(valid) => valid,
        Err(failure) => return fail(failure),
    };
    let resolved = {
        let store = match open_store(&state, &identity) {
            Ok(store) => store,
            Err(response) => return response,
        };
        let mut env = super::client::pairs(&valid.row.env_plain);
        let mut headers = super::client::pairs(&valid.row.headers_plain);
        let mut values: Vec<String> = Vec::new();
        let stored: Vec<(String, String, String)> = match (&body.id, secrets::key_for(&state.app, account)) {
            (Some(id), Some(key)) if store.mcp_server_get(account, id).ok().flatten().is_some() => store
                .mcp_secrets_sealed(account, id)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(kind, name, sealed)| secrets::open(&key, account, id, &kind, &name, &sealed).map(|v| (kind, name, v)))
                .collect(),
            _ => Vec::new(),
        };
        // The stored secrets are redacted from the answer even when the draft replaced them.
        values.extend(stored.iter().map(|(_, _, value)| value.clone()));
        for (kind, name, value) in &valid.secrets {
            let value = match value {
                Some(value) => value.clone(),
                None => match stored.iter().find(|(k, n, _)| k == kind && n == name) {
                    Some((_, _, value)) => value.clone(),
                    None => return bad_field(if *kind == "env" { "env" } else { "headers" }, &format!("The secret `{name}` needs a value.")),
                },
            };
            values.push(value.clone());
            if *kind == "env" {
                env.push((name.clone(), value));
            } else {
                headers.push((name.clone(), value));
            }
        }
        Resolved::new(valid.row.clone(), env, headers, values)
    };
    let outcome = manager::test(&state.app, &resolved).await;
    Json(probe_json(&resolved, outcome, None)).into_response()
}

async fn tools(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    if let Err(response) = server_of(&store, &identity, &id) {
        return response;
    }
    let Ok(rows) = store.mcp_tools_of(&identity.account, &id) else { return unavailable() };
    let none = Redactor::default();
    Json(json!({ "tools": rows.iter().map(|tool| tool_view(tool, &none)).collect::<Vec<_>>() })).into_response()
}

#[derive(Deserialize)]
struct EnableBody {
    enabled: bool,
}

async fn tool_enable(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((id, name)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let body: EnableBody = match parse(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    if let Err(response) = server_of(&store, &identity, &id) {
        return response;
    }
    match store.mcp_tool_enable(&identity.account, &id, &name, body.enabled) {
        Ok(true) => Json(json!({ "name": name, "enabled": body.enabled })).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "not_found", "Unknown tool."),
        Err(_) => unavailable(),
    }
}

fn grants_json(store: &Store, account: &str, server: &ServerRow, tree: &Tree) -> Value {
    let grants = store.mcp_grants_of(account, Some(&server.id), CLIENT_BOTS).unwrap_or_default();
    let tools = store.mcp_tools_of(account, &server.id).unwrap_or_default();
    let mut effective = serde_json::Map::new();
    for space in tree.spaces() {
        if let Some(allowed) = grants::effective_for(&grants, &tools, tree, space) {
            effective.insert(space.clone(), json!(allowed));
        }
    }
    json!({
        "grants": grants.iter().map(|g| json!({ "space": g.space, "tools": g.tools })).collect::<Vec<_>>(),
        "effective": effective,
    })
}

async fn grants_of(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(id): Path<String>) -> Response {
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let server = match server_of(&store, &identity, &id) {
        Ok(row) => row,
        Err(response) => return response,
    };
    let tree = match tree_of(&store, &identity.account) {
        Ok(tree) => tree,
        Err(response) => return response,
    };
    Json(grants_json(&store, &identity.account, &server, &tree)).into_response()
}

#[derive(Deserialize, Default)]
struct GrantBody {
    #[serde(default)]
    tools: Option<Vec<String>>,
}

async fn grant_put(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((id, space)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let body: GrantBody = match parse(&bytes) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let server = match server_of(&store, &identity, &id) {
        Ok(row) => row,
        Err(response) => return response,
    };
    let tree = match tree_of(&store, account) {
        Ok(tree) => tree,
        Err(response) => return response,
    };
    if !tree.contains(&space) {
        return no_space();
    }
    let grants = store.mcp_grants_of(account, Some(&server.id), CLIENT_BOTS).unwrap_or_default();
    let tools = store.mcp_tools_of(account, &server.id).unwrap_or_default();
    match grants::check_write(&grants, &tools, &tree, &space, &body.tools) {
        Ok(()) => {}
        Err(Refusal::UnknownTool(tool)) => return bad_field("tools", &format!("The server has no tool `{}`.", tool.chars().take(60).collect::<String>())),
        Err(Refusal::Widening(tool)) => {
            return error(
                StatusCode::CONFLICT,
                "widening",
                &format!("A branch can only narrow what its ancestors grant: `{}` is not allowed above.", tool.chars().take(60).collect::<String>()),
            )
        }
    }
    let grant = GrantRow { server_id: server.id.clone(), client: CLIENT_BOTS.into(), space, tools: body.tools };
    if store.mcp_grant_set(account, &grant, arcula_core::now()).is_err() {
        return unavailable();
    }
    Json(grants_json(&store, account, &server, &tree)).into_response()
}

async fn grant_delete(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((id, space)): Path<(String, String)>,
) -> Response {
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let server = match server_of(&store, &identity, &id) {
        Ok(row) => row,
        Err(response) => return response,
    };
    let tree = match tree_of(&store, account) {
        Ok(tree) => tree,
        Err(response) => return response,
    };
    let _ = store.mcp_grant_clear(account, &id, CLIENT_BOTS, &space);
    Json(grants_json(&store, account, &server, &tree)).into_response()
}

#[derive(Deserialize)]
struct CallsQuery {
    limit: Option<usize>,
}

async fn calls(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
    Query(query): Query<CallsQuery>,
) -> Response {
    let store = match open_store(&state, &identity) {
        Ok(store) => store,
        Err(response) => return response,
    };
    if let Err(response) = server_of(&store, &identity, &id) {
        return response;
    }
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let Ok(rows) = store.mcp_calls_of(&identity.account, &id, limit) else { return unavailable() };
    let list: Vec<Value> = rows
        .iter()
        .map(|call| {
            json!({
                "id": call.id, "client": call.client, "space": call.space, "tool": call.tool, "status": call.status,
                "args": call.args, "result": call.result, "duration_ms": call.duration_ms, "at": call.created_at,
            })
        })
        .collect();
    Json(json!({ "calls": list })).into_response()
}
