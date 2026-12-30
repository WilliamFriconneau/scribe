// SPDX-License-Identifier: AGPL-3.0-only
//! Command line management of the harnesses: `scribe bots provider add|list|test|remove`,
//! `scribe bots bind` and `scribe bots unbind`.
//!
//! These functions write the same registry rows as the API of `provider_routes`: they use the
//! same validation (`provider_config::apply` and `validate`) and the same store calls, so a
//! row made here is indistinguishable from one made over HTTP. Nothing here reads, prints or
//! stores a secret: a provider only points at a credential location under the provider home.

use std::time::Duration;

use arcula_core::bots::bootstrap::live_spaces;
use arcula_core::bots::providers::ProviderRow;
use arcula_core::Store;
use serde_json::{json, Value};

use super::binding::DEMO;
use super::provider::cli::{claude, pi};
use super::provider::SessionRequest;
use super::provider_config::{apply, validate, BuildError, ProvidersConfig, ProvidersRuntime};

const TEST_SYSTEM: &str = "You are a connectivity test of a provider. Answer in one short sentence and use no tools.";
const TEST_PROMPT: &str = "Reply with the single word: ok.";
const TEST_BUDGET_USD: f64 = 0.25;
const TEST_DEADLINE: Duration = Duration::from_secs(120);

fn blank(now: i64) -> ProviderRow {
    ProviderRow {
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
        created_at: now,
        updated_at: now,
    }
}

fn describe(row: &ProviderRow, config: &ProvidersConfig) -> Value {
    let runtime = ProvidersRuntime::new(config.clone());
    json!({
        "id": row.id,
        "kind": row.kind,
        "label": row.label,
        "executable": row.executable,
        "credential_ref": row.credential_ref,
        // Whether the credential file exists. Its content is never read.
        "credentials_present": runtime.credentials_present(row),
        "default_model": row.default_model,
        "effort": row.effort,
        "budget_usd": row.budget_usd,
        "enabled": row.enabled,
        "version_policy": row.version_policy,
        "version_pin": row.version_pin,
        "options": serde_json::from_str::<Value>(&row.options).unwrap_or(Value::Null),
    })
}

/// Create a provider from a JSON object of the fields of the API.
pub fn provider_add(store: &Store, account: &str, body: &Value, config: &ProvidersConfig, now: i64) -> Result<Value, String> {
    let mut row = blank(now);
    apply(&mut row, body, true)
        .and_then(|()| validate(&row))
        .map_err(|i| format!("{}: {}", i.field, i.message))?;
    match store.provider_insert(account, &row) {
        Ok(true) => Ok(describe(&row, config)),
        Ok(false) => Err(format!("a provider `{}` already exists", row.id)),
        Err(error) => Err(format!("the registry cannot be written: {error}")),
    }
}

/// Every provider of the account.
pub fn provider_list(store: &Store, account: &str, config: &ProvidersConfig) -> Result<Value, String> {
    let rows = store.providers_of(account).map_err(|e| e.to_string())?;
    Ok(json!({
        "providers": rows.iter().map(|row| describe(row, config)).collect::<Vec<_>>(),
        "configured": config.home.is_some(),
    }))
}

/// Delete a provider; refused while a space is bound to it.
pub fn provider_remove(store: &Store, account: &str, id: &str) -> Result<(), String> {
    let users = store.provider_users(account, id).map_err(|e| e.to_string())?;
    if !users.is_empty() {
        return Err(format!("still bound to: {}; unbind them first", users.join(", ")));
    }
    match store.provider_delete(account, id) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("unknown provider `{id}`")),
        Err(error) => Err(error.to_string()),
    }
}

/// Start a throwaway session of the provider in the sandbox, send one short prompt, report.
/// The answer is `{"ok": true, "report": ...}` or `{"ok": false, "error": {"code", "message"}}`.
pub async fn provider_test(store: &Store, account: &str, id: &str, config: &ProvidersConfig, prompt: Option<&str>) -> Result<Value, String> {
    let row = store
        .provider_get(account, id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("unknown provider `{id}`"))?;
    let prompt = prompt.unwrap_or(TEST_PROMPT);
    if row.kind == "demo" {
        return Ok(json!({ "ok": true, "report": { "model": "demo", "cost_usd": 0.0 } }));
    }
    let runtime = ProvidersRuntime::new(config.clone());
    if runtime.config.home.is_none() {
        return Err("the provider home is not configured (ARCULA_BOTS_PROVIDERS_HOME)".into());
    }
    let workspace = runtime.config.workspace_root.join(format!("{}-test-{}", row.id, uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).map_err(|e| format!("cannot create the test workspace: {}", e.kind()))?;
    let built = runtime.build(&row, &workspace, None).await;
    let outcome = match built {
        Err(BuildError::Sandbox(e)) => Ok(json!({ "ok": false, "error": { "code": "sandbox_unavailable", "message": e.to_string() } })),
        Err(BuildError::NoHome) => Err("the provider home is not configured".to_string()),
        Err(BuildError::Invalid(i)) => Err(format!("{}: {}", i.field, i.message)),
        Err(BuildError::Other(m)) => Err(m),
        Ok(provider) => {
            let cap = row.budget_usd.map_or(TEST_BUDGET_USD, |b| b.min(TEST_BUDGET_USD));
            let request = SessionRequest {
                system: TEST_SYSTEM.into(),
                model: None,
                options: json!({ "tools": [], "budget_usd": cap }),
            };
            Ok(match provider.run_test(prompt, request, TEST_DEADLINE).await {
                Ok(report) => json!({ "ok": true, "report": {
                    "version": report.version, "version_status": report.version_status, "model": report.model,
                    "input_tokens": report.input_tokens, "output_tokens": report.output_tokens,
                    "cached_input_tokens": report.cached_input_tokens, "cost_usd": report.cost_usd,
                    "reply_chars": report.reply_chars, "elapsed_ms": report.elapsed_ms,
                } }),
                Err(failure) => json!({ "ok": false, "error": { "code": failure.code, "message": failure.message } }),
            })
        }
    };
    let _ = std::fs::remove_dir_all(&workspace);
    outcome
}

/// Bind a folder to a provider of the registry (or to `demo`).
pub fn bind(store: &Store, account: &str, space: &str, provider: &str, model: Option<&str>, effort: Option<&str>, now: i64) -> Result<Value, String> {
    let state = store.state().map_err(|e| e.to_string())?;
    if !live_spaces(&state, account).contains_key(space) {
        return Err(format!("unknown folder `{space}`"));
    }
    let (model, effort) = if provider == DEMO {
        if model.is_some() || effort.is_some() {
            return Err("the demo provider takes no model or effort".into());
        }
        (None, None)
    } else {
        let row = store
            .provider_get(account, provider)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("unknown provider `{provider}`; add it first"))?;
        if !row.enabled {
            return Err(format!("provider `{provider}` is disabled"));
        }
        // The same checks as a registry row: the model and the effort are values of its kind.
        let mut check = row.clone();
        check.default_model = model.map(str::to_string).or(check.default_model);
        check.effort = effort.map(str::to_string).or(check.effort);
        validate(&check).map_err(|i| format!("{}: {}", i.field, i.message))?;
        (model, effort)
    };
    match store.bot_settings_bind(account, space, provider, model, effort, now) {
        Ok(true) => Ok(json!({ "space": space, "provider": provider, "model": model, "effort": effort })),
        Ok(false) => Err(format!("the bot of `{space}` was retired")),
        Err(error) => Err(error.to_string()),
    }
}

fn live_folder(store: &Store, account: &str, space: &str) -> Result<std::sync::Arc<arcula_core::State>, String> {
    let state = store.state().map_err(|e| e.to_string())?;
    if !live_spaces(&state, account).contains_key(space) {
        return Err(format!("unknown folder `{space}`"));
    }
    Ok(state)
}

/// Set the explicit mode of the bot of a folder; `inherit-default` clears it.
pub fn set_mode(store: &Store, account: &str, space: &str, mode: &str, _now: i64) -> Result<Value, String> {
    let state = live_folder(store, account, space)?;
    let value = if mode == "inherit-default" { None } else { Some(mode) };
    let parsed = match value {
        Some(value) => Some(arcula_core::bots::autonomy::modes::Mode::parse(value).ok_or_else(|| format!("unknown mode `{value}` (plan, exec, hybrid or inherit-default)"))?),
        None => None,
    };
    // The one place a mode is written: what the engine enforces and what the prompt says.
    store.autonomy_mode_set(account, space, parsed, &live_spaces(&state, account)).map_err(|e| e.to_string())?;
    Ok(json!(value))
}

/// Set the permanent roles worn by a folder: names, `none`, or `inherit`. Every name must be a role
/// of the library (a folder under the roles folder of the general folder).
pub fn set_roles(store: &Store, account: &str, space: &str, roles: &str, now: i64) -> Result<Value, String> {
    let state = live_folder(store, account, space)?;
    let list: Option<Vec<String>> = match roles.trim() {
        "inherit" => None,
        "none" | "" => Some(Vec::new()),
        names => Some(names.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect()),
    };
    if let Some(list) = &list {
        let general = super::config::BotsConfig::from_env().general_space;
        let tree = arcula_core::laws::Tree::new(live_spaces(&state, account), Some(general.as_str()).filter(|g| !g.is_empty()));
        let known = arcula_core::roles::role_spaces(&tree);
        if let Some(unknown) = list.iter().find(|name| !known.contains(name)) {
            return Err(format!("unknown role `{unknown}` (known: {})", if known.is_empty() { "none".to_string() } else { known.join(", ") }));
        }
    }
    match store.bot_settings_set_roles(account, space, list.as_deref(), now) {
        Ok(true) => Ok(json!(list)),
        Ok(false) => Err(format!("the bot of `{space}` was retired")),
        Err(error) => Err(error.to_string()),
    }
}

/// Set the tool ceiling of a role folder: tool names, or `none` to remove it.
pub fn set_tool_ceiling(store: &Store, account: &str, space: &str, tools: &str, now: i64) -> Result<Value, String> {
    live_folder(store, account, space)?;
    let list: Option<Vec<String>> = match tools.trim() {
        "none" => None,
        names => Some(names.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect()),
    };
    match store.bot_settings_set_tool_ceiling(account, space, list.as_deref(), now) {
        Ok(true) => Ok(json!(list)),
        Ok(false) => Err(format!("the bot of `{space}` was retired")),
        Err(error) => Err(error.to_string()),
    }
}

/// Remove the binding of a folder: it follows its nearest bound ancestor, or the demo provider.
pub fn unbind(store: &Store, account: &str, space: &str, now: i64) -> Result<Value, String> {
    match store.bot_settings_unbind(account, space, now) {
        Ok(changed) => Ok(json!({ "space": space, "unbound": changed })),
        Err(error) => Err(error.to_string()),
    }
}

/// Efforts accepted by a kind, for the help text.
pub fn efforts(kind: &str) -> &'static [&'static str] {
    match kind {
        "pi" => pi::THINKING_LEVELS,
        "claude" => claude::EFFORTS,
        _ => &[],
    }
}
