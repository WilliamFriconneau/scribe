// SPDX-License-Identifier: AGPL-3.0-only
//! `/api/bots/v1/harness/legacy-import`: show the report of the import of a previous tool's keys,
//! and run it when the server user can read the key store. When it cannot, the answer carries the
//! exact command for the person who administers the machine. See [`super::legacy`].

use std::path::PathBuf;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{accounts, legacy, now};
use crate::bots::auth::Identity;
use crate::bots::web::{error, BotsState};

pub fn mount(router: Router<BotsState>) -> Router<BotsState> {
    router
        .route("/api/bots/v1/harness/legacy-import", get(show))
        .route("/api/bots/v1/harness/legacy-import/run", post(run))
}

fn vault_path() -> Option<PathBuf> {
    std::env::var(legacy::ENV_VAULT).ok().map(PathBuf::from).filter(|p| p.is_absolute())
}

/// The command the machine administrator runs. Only names of keys go on it, never a value.
fn command_for(account: &str, vault: Option<&PathBuf>, providers_home: Option<&PathBuf>, names: &[String], dry_run: bool) -> String {
    let mut parts = vec!["sudo".to_string(), "scribe".into(), "bots".into(), "import-legacy-accounts".into(), "--account".into(), account.to_string()];
    parts.push("--vault".into());
    parts.push(vault.map(|p| p.display().to_string()).unwrap_or_else(|| "<key store path>".into()));
    if let Some(home) = providers_home {
        parts.push("--providers-home".into());
        parts.push(home.display().to_string());
    }
    if dry_run {
        parts.push("--dry-run".into());
    }
    for name in names {
        parts.push("--only".into());
        parts.push(name.clone());
    }
    parts.join(" ")
}

fn report_file(state: &BotsState) -> Option<PathBuf> {
    state.harness.config.home.as_ref().map(|h| h.join(legacy::REPORT_FILE))
}

fn last_report(state: &BotsState) -> Value {
    report_file(state)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

async fn show(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let vault = vault_path();
    let readable = vault.as_deref().is_some_and(legacy::readable);
    let home = state.harness.config.home.clone();
    Json(json!({
        "configured": vault.is_some(),
        "readable": readable,
        "command": command_for(&identity.account, vault.as_ref(), home.as_ref(), &[], true),
        "run_command": command_for(&identity.account, vault.as_ref(), home.as_ref(), &[], false),
        "report": last_report(&state),
        "known": legacy::PROVIDER_KEYS.iter().map(|(n, p)| json!({ "name": n, "provider": p })).collect::<Vec<_>>(),
        "subscriptions_redone": ["claude", "codex"],
    }))
    .into_response()
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RunBody {
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    dry_run: bool,
}

async fn run(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let body: RunBody = if bytes.is_empty() {
        RunBody::default()
    } else {
        match serde_json::from_slice(&bytes) {
            Ok(b) if bytes.len() <= 8 * 1024 => b,
            _ => return error(StatusCode::BAD_REQUEST, "bad_request", "The request body is not the expected JSON."),
        }
    };
    if body.names.len() > 32 || body.names.iter().any(|n| n.len() > 64) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid", "Too many or too long names.");
    }
    let vault = vault_path();
    let home = state.harness.config.home.clone();
    let command = command_for(&identity.account, vault.as_ref(), home.as_ref(), &body.names, body.dry_run);
    let (Some(vault), Some(store)) = (vault.clone(), state.harness.accounts()) else {
        return Json(json!({ "ok": false, "needs_privilege": true, "configured": vault.is_some(), "command": command })).into_response();
    };
    if !legacy::readable(&vault) {
        return Json(json!({ "ok": false, "needs_privilege": true, "configured": true, "command": command })).into_response();
    }
    let scope = accounts::scope_of(&identity.account);
    let names = body.names.clone();
    let dry = body.dry_run;
    let result = tokio::task::spawn_blocking(move || legacy::run(&store, &scope, &vault, &names, dry, now())).await;
    match result {
        Ok(Ok(report)) => {
            if let (Some(file), Ok(bytes)) = (report_file(&state), serde_json::to_vec_pretty(&report)) {
                let _ = super::files::write_private(&file, &bytes);
            }
            tracing::info!(account = %identity.account, imported = report.found.iter().filter(|e| e.imported).count(), "legacy keys import");
            Json(json!({ "ok": true, "report": report })).into_response()
        }
        Ok(Err(why)) => error(StatusCode::UNPROCESSABLE_ENTITY, "import_failed", &why),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "The import could not run."),
    }
}
