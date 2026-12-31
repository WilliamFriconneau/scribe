// SPDX-License-Identifier: AGPL-3.0-only
//! Folder creation for the workspace: `POST /api/bots/v1/spaces` (#348).
//!
//! Creates a folder (space), its bot, its mode, its optional role and its optional job description
//! and workflow (stored as the folder's laws). Everything is validated before the first write. The
//! route runs behind the guard of [`super::web`] and acts for the person of the account.

use arcula_core::laws::{self, ItemKind, NewItem, Tree};
use arcula_core::roles;
use arcula_core::{EventKind, NewEvent};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;

use super::api::{unavailable, visible};
use super::auth::Identity;
use super::laws_routes::{parse, refuse, Open};
use super::web::{error, BotsState};

const ACTOR: &str = "workspace";
const NAME_MAX: usize = 64;
const LABEL_MAX: usize = 120;

fn invalid(field: &str, message: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": { "code": "invalid", "message": message, "field": field } }))).into_response()
}

fn clean(value: &str, field: &'static str, max: usize, required: bool) -> Result<String, Response> {
    let value = value.trim();
    if value.is_empty() && required {
        return Err(invalid(field, &format!("{field} is required.")));
    }
    if value.chars().count() > max {
        return Err(invalid(field, &format!("{field} is too long (max {max} characters).")));
    }
    if value.contains('\0') {
        return Err(invalid(field, &format!("{field} holds a forbidden character.")));
    }
    Ok(value.to_string())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewLaw {
    kind: Option<String>,
    title: Option<String>,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewFolder {
    name: String,
    label: Option<String>,
    parent: Option<String>,
    mode: Option<String>,
    roles: Option<Vec<String>>,
    #[serde(default)]
    laws: Vec<NewLaw>,
}

fn open_account(state: &BotsState, identity: &Identity) -> Result<Open, ()> {
    let store = state.app.memory(&identity.account).ok_or(())?;
    let replayed = store.state().map_err(|_| ())?;
    let spaces = visible(&replayed, &identity.account);
    let tree = Tree::new(spaces, Some(state.runtime.config.general_space.as_str()));
    Ok(Open { store, state: replayed, tree })
}

/// `POST /api/bots/v1/spaces`: create a folder with its bot, mode, roles and laws.
pub async fn create(State(state): State<BotsState>, Extension(identity): Extension<Identity>, bytes: Bytes) -> Response {
    let Ok(mut bare) = open_account(&state, &identity) else { return unavailable() };
    let input: NewFolder = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let account = identity.account.as_str();
    let name = input.name.trim().to_string();
    if !valid_name(&name) {
        return invalid("name", "name must use lowercase letters, digits and hyphens, and be at most 64 characters.");
    }
    let label = match input.label.as_deref() {
        Some(value) if !value.trim().is_empty() => match clean(value, "label", LABEL_MAX, true) {
            Ok(label) => label,
            Err(response) => return response,
        },
        _ => name.clone(),
    };
    let parent = input.parent.as_deref().map(str::trim).filter(|p| !p.is_empty()).map(str::to_string);
    if let Some(parent) = &parent {
        if parent == &name {
            return invalid("parent", "a folder cannot be its own parent.");
        }
        if !bare.tree.parents.contains_key(parent) {
            return error(StatusCode::NOT_FOUND, "not_found", "Unknown parent folder.");
        }
    }
    // A folder name is unique in the account, retired folders included.
    if bare.state.spaces.contains_key(&(account.to_string(), name.clone())) || bare.tree.parents.contains_key(&name) {
        return error(StatusCode::CONFLICT, "refused", "A folder with this name already exists.");
    }
    if bare.store.bot(account, &name).ok().flatten().is_some_and(|bot| bot.retired_at.is_some()) {
        return error(StatusCode::CONFLICT, "refused", "The bot of this folder was retired.");
    }
    let explicit = match input.mode.as_deref() {
        None => None,
        Some(value) => match arcula_core::bots::autonomy::modes::Mode::parse(value) {
            Some(mode) => Some(mode),
            None => return invalid("mode", "mode must be `plan`, `exec`, `hybrid` or null."),
        },
    };
    if let Some(list) = &input.roles {
        let known = roles::role_spaces(&bare.tree);
        if let Some(unknown) = list.iter().find(|name| !known.contains(name)) {
            return invalid("roles", &format!("`{}` is not a role of the library.", unknown.chars().take(60).collect::<String>()));
        }
    }
    if input.laws.len() > laws::IMPORT_MAX {
        return invalid("laws", &format!("send at most {} laws.", laws::IMPORT_MAX));
    }
    let mut new_items = Vec::with_capacity(input.laws.len());
    for law in &input.laws {
        let kind = match law.kind.as_deref() {
            None => ItemKind::Law,
            Some(value) => match ItemKind::parse(value) {
                Some(kind) => kind,
                None => return invalid("laws", "kind must be `law` or `truth`."),
            },
        };
        let title = match law.title.as_deref() {
            Some(value) => match clean(value, "title", laws::TITLE_MAX, false) {
                Ok(title) => title,
                Err(_) => return invalid("laws", &format!("a title is at most {} characters.", laws::TITLE_MAX)),
            },
            None => String::new(),
        };
        let text = match clean(&law.text, "text", laws::TEXT_MAX, true) {
            Ok(text) => text,
            Err(_) => return invalid("laws", &format!("a law text is required and at most {} characters.", laws::TEXT_MAX)),
        };
        new_items.push(NewItem { kind: Some(kind), title, text, source: None });
    }

    let now = arcula_core::now();
    let batch = vec![
        NewEvent {
            account: account.to_string(),
            space: name.clone(),
            kind: EventKind::SpaceCreated,
            at: now,
            actor: ACTOR.to_string(),
            payload: json!({}),
        },
        NewEvent {
            account: account.to_string(),
            space: name.clone(),
            kind: EventKind::SpaceLabeled,
            at: now,
            actor: ACTOR.to_string(),
            payload: json!({ "label": label, "parent": parent }),
        },
    ];
    if bare.store.append_batch(batch).is_err() {
        return unavailable();
    }
    let mut store = bare.store;
    let Ok(replayed) = store.state() else { return unavailable() };
    let spaces = visible(&replayed, account);
    let tree = Tree::new(spaces.clone(), Some(state.runtime.config.general_space.as_str()));
    match store.bot_ensure(account, &name, now) {
        Ok(true) => {}
        Ok(false) => return error(StatusCode::CONFLICT, "refused", "The bot of this folder was retired."),
        Err(_) => return unavailable(),
    }
    if let Some(list) = &input.roles {
        match store.bot_settings_set_roles(account, &name, Some(list), now) {
            Ok(true) => {}
            Ok(false) => return error(StatusCode::CONFLICT, "refused", "The bot of this folder was retired."),
            Err(_) => return unavailable(),
        }
    }
    if store.autonomy_mode_set(account, &name, explicit, &spaces).is_err() {
        return unavailable();
    }
    let created = if new_items.is_empty() {
        Vec::new()
    } else {
        match laws::import_items(&mut store, &replayed, &tree, account, &name, &new_items, ACTOR, now) {
            Ok((items, _)) => items,
            Err(failure) => return refuse(failure),
        }
    };
    (
        StatusCode::CREATED,
        Json(json!({
            "space": {
                "id": name,
                "name": name,
                "label": label,
                "parent": parent,
                "mode": explicit.map(|mode| mode.as_str()),
                "roles": input.roles,
            },
            "items": created.iter().map(|item| json!({
                "id": item.id,
                "kind": item.kind.as_str(),
                "title": item.title,
                "text": item.text,
            })).collect::<Vec<_>>(),
        })),
    )
        .into_response()
}
