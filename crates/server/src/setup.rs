// SPDX-License-Identifier: AGPL-3.0-only
//! First-sign-in setup: one flat page, "Validate the proposed setup", showing the account's
//! current configuration. Validate accepts it as it is: nothing is created or changed.
//! No wizard, nothing that folds or moves. The acceptance lives in the database (setting
//! `setup:{account}`); an account that already validated goes straight to the application.

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Form,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::site::{csrf_ok, current_account, escape, is_owner, page};
use crate::App;

fn key(account: &str) -> String {
    format!("setup:{account}")
}

/// What is stored for the account. Keys written by earlier versions are kept as they are.
fn load(app: &App, account: &str) -> Map<String, Value> {
    app.store
        .lock()
        .ok()
        .and_then(|store| store.setting(&key(account)).ok().flatten())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn validated(setup: &Map<String, Value>) -> bool {
    setup.get("validated") == Some(&Value::Bool(true))
}

fn save(app: &App, account: &str) -> bool {
    let mut setup = load(app, account);
    setup.insert("validated".into(), Value::Bool(true));
    let raw = Value::Object(setup).to_string();
    app.store.lock().ok().and_then(|store| store.set_setting(&key(account), &raw).ok()).is_some()
}

fn render(app: &App, account: &str) -> Response {
    let current: Vec<String> = crate::vaults::config(app, account)
        .iter()
        .map(|e| escape(e.name.as_deref().unwrap_or(&e.space)))
        .collect();
    let rest = if current.is_empty() {
        "Your current vaults and aliases stay as they are.".to_string()
    } else {
        format!("Your current vaults stay as they are: {}.", current.join(", "))
    };
    let body = format!(
        "<h1>Validate the proposed setup</h1><form method=\"post\" action=\"/app/validate\"><p>{rest}</p><p><button type=\"submit\" class=\"btn\">Validate</button></p></form>"
    );
    page("Validate the proposed setup", &body).into_response()
}

pub async fn setup_page(State(app): State<App>, headers: HeaderMap) -> Response {
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    if !is_owner(&app, &account) || validated(&load(&app, &account)) {
        return Redirect::to("/app").into_response();
    }
    render(&app, &account)
}

#[derive(Deserialize)]
pub struct SetupForm {
    #[serde(default)]
    csrf: String,
}

pub async fn setup_save(State(app): State<App>, headers: HeaderMap, Form(form): Form<SetupForm>) -> Response {
    if !csrf_ok(&headers, &form.csrf) {
        return (StatusCode::FORBIDDEN, page("Security", "<p>The page expired. Reload and try again.</p>")).into_response();
    }
    let Some(account) = current_account(&app, &headers) else {
        return Redirect::to("/").into_response();
    };
    if !is_owner(&app, &account) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !save(&app, &account) {
        return (StatusCode::INTERNAL_SERVER_ERROR, page("Setup", "<p>The setup could not be saved. Nothing was changed.</p>")).into_response();
    }
    Redirect::to("/app").into_response()
}
