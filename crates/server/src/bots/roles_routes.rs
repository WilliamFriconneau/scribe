// SPDX-License-Identifier: AGPL-3.0-only
//! Permanent roles of the bots API (docs/bots-roles.md): the library of roles, the roles a
//! folder wears, its mode and the tool ceiling of a role.
//!
//! A role is a folder under the `roles` folder of the general folder; its laws and truths are
//! edited with the laws routes of that folder, its skills here. Everything runs behind the guard
//! of [`super::web`] and acts for the person of the account.

use std::collections::BTreeMap;

use arcula_core::org::Mode;
use arcula_core::roles;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::api::unavailable;
use super::auth::Identity;
use super::laws_routes::{open, parse, refuse, Open};
use super::web::{error, BotsState};

fn invalid(field: &str, message: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": { "code": "invalid", "message": message, "field": field } }))).into_response()
}

fn settings_and_instructions(open: &Open, account: &str) -> Option<(BTreeMap<String, arcula_core::bots::read::SettingsRow>, BTreeMap<String, String>)> {
    let settings = open.store.bot_settings_of(account).ok()?;
    let instructions = open
        .store
        .bots_of(account)
        .ok()?
        .into_iter()
        .filter(|(_, bot)| bot.retired_at.is_none())
        .map(|(name, bot)| (name, bot.instructions))
        .collect();
    Some((settings, instructions))
}

/// Everything about one role, for the library page and the pickers.
fn role_view(open: &Open, account: &str, name: &str, full: bool) -> Option<Value> {
    let (settings, instructions) = settings_and_instructions(open, account)?;
    // The role as a folder that wears it would be told: resolve it through a throwaway setting.
    let mut worn = settings.clone();
    let row = worn.entry(name.to_string()).or_insert_with(|| arcula_core::bots::read::SettingsRow {
        provider: None,
        model: None,
        effort: None,
        mode: None,
        roles: None,
        tool_ceiling: None,
        context_tokens: None,
        budget_tokens: None,
        updated_at: 0,
    });
    row.roles = Some(vec![name.to_string()]);
    let resolved = roles::resolve(&open.state, account, &open.tree, &worn, &instructions, name);
    let def = resolved.defs.into_iter().next()?;
    let worn_by: Vec<String> = open
        .tree
        .parents
        .keys()
        .filter(|folder| roles::worn_names(&open.tree.parents, &settings, folder).0.iter().any(|r| r == name))
        .cloned()
        .collect();
    Some(json!({
        "name": def.name,
        "label": def.label,
        "method": def.method,
        "mode": def.mode,
        "harness": def.harness,
        "model": def.model,
        "effort": def.effort,
        "tool_ceiling": def.tool_ceiling,
        "laws": def.laws,
        "truths": def.truths,
        "skills": def.skills.iter().map(|s| if full {
            json!({ "id": s.id, "name": s.name, "description": s.description, "procedure": s.procedure })
        } else {
            json!({ "id": s.id, "name": s.name, "description": s.description })
        }).collect::<Vec<_>>(),
        "worn_by": worn_by,
    }))
}

/// `GET roles`: the library.
pub async fn library(State(state): State<BotsState>, Extension(identity): Extension<Identity>) -> Response {
    let Ok(bare) = open_any(&state, &identity) else { return unavailable() };
    let names = roles::role_spaces(&bare.tree);
    let list: Vec<Value> = names.iter().filter_map(|name| role_view(&bare, &identity.account, name, false)).collect();
    Json(json!({ "roles_folder": roles::ROLES_SPACE, "general": bare.tree.general, "roles": list })).into_response()
}

/// The open memory without naming a folder (the library is account wide).
fn open_any(state: &BotsState, identity: &Identity) -> Result<Open, ()> {
    let store = state.app.memory(&identity.account).ok_or(())?;
    let replayed = store.state().map_err(|_| ())?;
    let spaces = super::api::visible(&replayed, &identity.account);
    let tree = arcula_core::laws::Tree::new(spaces, Some(state.runtime.config.general_space.as_str()));
    Ok(Open { store, state: replayed, tree })
}

/// `GET roles/{role}`: one role with its skills in full.
pub async fn read(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(role): Path<String>) -> Response {
    let Ok(bare) = open_any(&state, &identity) else { return unavailable() };
    if !roles::role_spaces(&bare.tree).contains(&role) {
        return error(StatusCode::NOT_FOUND, "not_found", "Unknown role.");
    }
    match role_view(&bare, &identity.account, &role, true) {
        Some(view) => Json(json!({ "role": view })).into_response(),
        None => unavailable(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewSkill {
    name: String,
    description: String,
    procedure: Option<String>,
}

/// `POST roles/{role}/skills`
pub async fn add_skill(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(role): Path<String>, bytes: Bytes) -> Response {
    let Ok(mut bare) = open_any(&state, &identity) else { return unavailable() };
    if !roles::role_spaces(&bare.tree).contains(&role) {
        return error(StatusCode::NOT_FOUND, "not_found", "Unknown role.");
    }
    let input: NewSkill = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    match arcula_core::laws::create_skill(
        &mut bare.store,
        &bare.state,
        &bare.tree,
        &identity.account,
        &role,
        &input.name,
        &input.description,
        input.procedure.as_deref().unwrap_or(""),
        "workspace",
        arcula_core::now(),
    ) {
        Ok(skill) => (StatusCode::CREATED, Json(json!({ "skill": skill }))).into_response(),
        Err(failure) => refuse(failure),
    }
}

/// `GET spaces/{id}/roles`: what the folder wears, resolved, and where it comes from.
pub async fn worn(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>) -> Response {
    let found = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let Some((settings, instructions)) = settings_and_instructions(&found, &identity.account) else { return unavailable() };
    let resolved = roles::resolve(&found.state, &identity.account, &found.tree, &settings, &instructions, &space);
    let own = settings.get(&space).and_then(|row| row.roles.clone());
    Json(json!({
        "space": space,
        "own": own,
        "from": resolved.from,
        "roles": resolved.defs.iter().map(|d| json!({ "name": d.name, "label": d.label })).collect::<Vec<_>>(),
        "tool_ceiling": resolved.tool_ceiling,
        "mode": resolved.mode,
        "notices": resolved.notices,
        "available": roles::role_spaces(&found.tree),
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wear {
    /// The roles worn; `null` follows the ancestors again, `[]` wears none here.
    roles: Option<Vec<String>>,
}

/// `PUT spaces/{id}/roles`
pub async fn wear(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let found = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Wear = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    if let Some(list) = &input.roles {
        let known = roles::role_spaces(&found.tree);
        if let Some(unknown) = list.iter().find(|name| !known.contains(name)) {
            return invalid("roles", &format!("`{}` is not a role of the library.", unknown.chars().take(60).collect::<String>()));
        }
    }
    match found.store.bot_settings_set_roles(&identity.account, &space, input.roles.as_deref(), arcula_core::now()) {
        Ok(true) => Json(json!({ "space": space, "roles": input.roles })).into_response(),
        Ok(false) => error(StatusCode::CONFLICT, "refused", "The bot of this folder was retired."),
        Err(_) => unavailable(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetMode {
    /// `plan`, `exec`, `hybrid`, or `null` for the default of the place in the tree.
    mode: Option<String>,
}

/// `PUT spaces/{id}/mode`
pub async fn set_mode(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let found = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: SetMode = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    if input.mode.as_deref().is_some_and(|m| Mode::parse(m).is_none()) {
        return invalid("mode", "mode must be `plan`, `exec`, `hybrid` or null.");
    }
    // The mode lives in the table of the autonomy engine; the settings of the prompt read it from there.
    let explicit = input.mode.as_deref().and_then(arcula_core::bots::autonomy::modes::Mode::parse);
    match found.store.autonomy_mode_set(&identity.account, &space, explicit, &found.tree.parents) {
        Ok(_) => Json(json!({ "space": space, "mode": input.mode })).into_response(),
        Err(_) => unavailable(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetCeiling {
    /// Tool names; `null` removes the ceiling.
    tools: Option<Vec<String>>,
}

/// `PUT spaces/{id}/tool-ceiling`: only a role folder has one.
pub async fn set_ceiling(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let found = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: SetCeiling = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    if !roles::role_spaces(&found.tree).contains(&space) {
        return error(StatusCode::CONFLICT, "refused", "Only a role folder has a tool ceiling.");
    }
    match found.store.bot_settings_set_tool_ceiling(&identity.account, &space, input.tools.as_deref(), arcula_core::now()) {
        Ok(true) => Json(json!({ "space": space, "tool_ceiling": input.tools })).into_response(),
        Ok(false) => error(StatusCode::CONFLICT, "refused", "The bot of this folder was retired."),
        Err(_) => unavailable(),
    }
}
