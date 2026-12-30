// SPDX-License-Identifier: AGPL-3.0-only
//! Laws and truths of the bots API, under `/api/bots/v1/spaces/{space}/laws` (docs/laws-and-truths.md).
//!
//! The data is memory data (`arcula_core::laws`), not bot configuration: a bot only reads the
//! effective list through the same resolver. These routes run behind the guard of [`super::web`]
//! (credential, origin, CSRF). The caller is the person of the account: they edit the items of
//! the folder they are looking at, never those it inherits. With `?as=<space>` a read answers as
//! the bot of that space would see it: a folder outside its subtree is refused (#207).

use std::collections::BTreeMap;

use arcula_core::laws::{self, ItemKind, NewItem, Tree, WriteError};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::api::{label_of, no_space, unavailable, visible};
use super::auth::Identity;
use super::perimeter::Tree as Perimeter;
use super::prompt_build;
use super::web::{error, BotsState};

const MAX_BODY: usize = 64 * 1024;
const ACTOR: &str = "workspace";

/// Everything a handler needs about the account: the store, its replayed state, the tree.
pub(super) struct Open {
    pub(super) store: arcula_core::Store,
    pub(super) state: std::sync::Arc<arcula_core::State>,
    pub(super) tree: Tree,
}

pub(super) fn open(state: &BotsState, identity: &Identity, space: &str) -> Result<Open, Response> {
    let store = state.app.memory(&identity.account).ok_or_else(unavailable)?;
    let replayed = store.state().map_err(|_| unavailable())?;
    let spaces = visible(&replayed, &identity.account);
    if !spaces.contains_key(space) {
        return Err(no_space());
    }
    let tree = Tree::new(spaces, Some(state.runtime.config.general_space.as_str()));
    Ok(Open { store, state: replayed, tree })
}

pub(super) fn refuse(error: WriteError) -> Response {
    match error {
        WriteError::Invalid { field, message } => {
            let body = json!({ "error": { "code": "invalid", "message": message, "field": field } });
            (StatusCode::BAD_REQUEST, Json(body)).into_response()
        }
        WriteError::NotFound => error_response(StatusCode::NOT_FOUND, "not_found", "Unknown item."),
        WriteError::Refused(message) => error_response(StatusCode::CONFLICT, "refused", &message),
        WriteError::Store(_) => unavailable(),
    }
}

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    error(status, code, message)
}

pub(super) fn parse<T: for<'de> Deserialize<'de>>(bytes: &Bytes) -> Result<T, Response> {
    if bytes.len() > MAX_BODY {
        return Err(error_response(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The request is too large."));
    }
    let bytes: &[u8] = if bytes.is_empty() { b"{}" } else { bytes };
    serde_json::from_slice(bytes)
        .map_err(|_| error_response(StatusCode::BAD_REQUEST, "invalid", "The request body is not the expected JSON."))
}

fn kind_of(text: &str) -> Result<ItemKind, Response> {
    ItemKind::parse(text).ok_or_else(|| {
        let body = json!({ "error": { "code": "invalid", "message": "kind must be `law` or `truth`.", "field": "kind" } });
        (StatusCode::BAD_REQUEST, Json(body)).into_response()
    })
}

#[derive(Deserialize)]
pub struct ReadQuery {
    #[serde(rename = "as")]
    actor: Option<String>,
}

/// The effective list with everything the workspace shows around it.
fn view(open: &Open, account: &str, space: &str) -> Value {
    // The same builder as the chat: what the bot of this folder is told, section by section.
    let settings = open.store.bot_settings_of(account).unwrap_or_default();
    let instructions: BTreeMap<String, String> = open
        .store
        .bots_of(account)
        .map(|bots| bots.into_iter().filter(|(_, bot)| bot.retired_at.is_none()).map(|(name, bot)| (name, bot.instructions)).collect())
        .unwrap_or_default();
    let general = open.tree.general.clone().unwrap_or_default();
    let built = prompt_build::build(Some(&open.store), &open.state, account, &general, &settings, &instructions, space, arcula_core::now());
    let effective = built.effective.clone();
    let held = laws::own(&open.state, account, space);
    let mut labels: BTreeMap<String, String> = BTreeMap::new();
    for name in effective.chain.iter().map(|link| &link.space) {
        labels.insert(name.clone(), label_of(&open.state, account, name));
    }
    for excepted in &effective.excepted {
        labels.entry(excepted.entry.owner.clone()).or_insert_with(|| label_of(&open.state, account, &excepted.entry.owner));
    }
    for entry in effective.laws.iter().chain(&effective.truths) {
        labels.entry(entry.owner.clone()).or_insert_with(|| label_of(&open.state, account, &entry.owner));
    }
    let sources: BTreeMap<String, Value> = effective
        .laws
        .iter()
        .chain(&effective.truths)
        .chain(effective.excepted.iter().map(|e| &e.entry))
        .filter_map(|entry| entry.source.as_ref())
        .filter_map(|source| {
            laws::resolve_source(&open.state, account, source)
                .map(|(id, space, version)| (source.clone(), json!({ "note_id": id, "space": space, "version": version })))
        })
        .collect();
    let parent = open.tree.parents.get(space).cloned().flatten();
    json!({
        "space": space,
        "label": label_of(&open.state, account, space),
        "parent": parent,
        "parent_label": parent.as_deref().map(|p| label_of(&open.state, account, p)),
        "general": effective.general,
        "is_general": effective.general.as_deref() == Some(space),
        "labels": labels,
        "sources": sources,
        "own_links": held.links,
        "own_exceptions": held.exceptions,
        "effective": effective,
        "text": built.prompt.text,
        "prompt": {
            "tokens": built.prompt.tokens,
            "sections": built.prompt.sections,
            "mode": built.mode,
            "roles": built.roles.defs.iter().map(|d| json!({ "name": d.name, "label": d.label })).collect::<Vec<_>>(),
            "roles_from": built.roles.from,
            "role_notices": built.roles.notices,
            "organisation": {
                "tokens": built.prompt.organisation.tokens,
                "full_tokens": built.prompt.organisation.full_tokens,
                "budget": built.prompt.organisation.budget,
                "folders": built.prompt.organisation.folders,
                "shown": built.prompt.organisation.shown,
                "folded": built.prompt.organisation.folded,
            },
            "domain_todo": {
                "domain": built.prompt.domain_todo.domain,
                "tokens": built.prompt.domain_todo.tokens,
                "budget": built.prompt.domain_todo.budget,
                "total": built.prompt.domain_todo.total,
                "omitted": built.prompt.domain_todo.omitted,
            },
        },
    })
}

/// `GET spaces/{space}/laws[?as=<space>]`
pub async fn read(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    Query(query): Query<ReadQuery>,
) -> Response {
    let open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    if let Some(actor) = query.actor.as_deref().filter(|actor| !actor.is_empty()) {
        let perimeter = Perimeter::new(&open.tree.parents);
        if let Err(denial) = perimeter.authorize(actor, &space) {
            if perimeter.contains(actor) {
                let _ = open.store.bot_ensure(&identity.account, actor, arcula_core::now());
                let _ = open.store.bot_audit(
                    &identity.account,
                    actor,
                    None,
                    "laws_read_refused",
                    &space,
                    &json!({ "code": denial.code }),
                    arcula_core::now(),
                );
            }
            return error_response(StatusCode::FORBIDDEN, "outside_perimeter", "That folder is outside the perimeter of this bot.");
        }
    }
    Json(view(&open, &identity.account, &space)).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    kind: String,
    title: Option<String>,
    text: String,
    source: Option<String>,
}

/// `POST spaces/{space}/laws/items`
pub async fn create(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Create = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let kind = match kind_of(&input.kind) {
        Ok(kind) => kind,
        Err(response) => return response,
    };
    let new = NewItem { kind: Some(kind), title: input.title.unwrap_or_default(), text: input.text, source: input.source };
    match laws::create_item(&mut open.store, &open.state, &open.tree, &identity.account, &space, &new, ACTOR, arcula_core::now()) {
        Ok(item) => (StatusCode::CREATED, Json(json!({ "item": item }))).into_response(),
        Err(error) => refuse(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    title: Option<String>,
    text: Option<String>,
}

/// `POST spaces/{space}/laws/items/{item}`
pub async fn update(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, item)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Edit = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    match laws::update_item(
        &mut open.store, &open.state, &identity.account, &space, &item, input.title.as_deref(), input.text.as_deref(), ACTOR, arcula_core::now(),
    ) {
        Ok(item) => Json(json!({ "item": item })).into_response(),
        Err(error) => refuse(error),
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Reason {
    reason: Option<String>,
}

/// `POST spaces/{space}/laws/items/{item}/retire`
pub async fn retire(
    State(state): State<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, item)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Reason = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    match laws::retire_item(&mut open.store, &open.state, &identity.account, &space, &item, input.reason.as_deref().unwrap_or(""), ACTOR, arcula_core::now()) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refuse(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Order {
    kind: String,
    ids: Vec<String>,
}

/// `POST spaces/{space}/laws/order`
pub async fn reorder(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Order = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let kind = match kind_of(&input.kind) {
        Ok(kind) => kind,
        Err(response) => return response,
    };
    match laws::reorder(&mut open.store, &open.state, &identity.account, &space, kind, &input.ids, ACTOR, arcula_core::now()) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refuse(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    target_space: String,
    target_item: String,
    reason: Option<String>,
}

/// `POST spaces/{space}/laws/links`
pub async fn link(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Target = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    match laws::add_link(&mut open.store, &open.state, &open.tree, &identity.account, &space, &input.target_space, &input.target_item, ACTOR, arcula_core::now()) {
        Ok(link) => (StatusCode::CREATED, Json(json!({ "link": link }))).into_response(),
        Err(error) => refuse(error),
    }
}

/// `POST spaces/{space}/laws/links/{link}/remove`
pub async fn unlink(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path((space, link)): Path<(String, String)>) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    match laws::remove_link(&mut open.store, &open.state, &identity.account, &space, &link, ACTOR, arcula_core::now()) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refuse(error),
    }
}

/// `POST spaces/{space}/laws/exceptions`
pub async fn except(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Target = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    match laws::add_exception(
        &mut open.store, &open.state, &open.tree, &identity.account, &space, &input.target_space, &input.target_item,
        input.reason.as_deref().unwrap_or(""), ACTOR, arcula_core::now(),
    ) {
        Ok(exception) => {
            // Journaled twice: the row of the base, and an audit row of the bot of the folder.
            let now = arcula_core::now();
            let _ = open.store.bot_ensure(&identity.account, &space, now);
            let _ = open.store.bot_audit(
                &identity.account, &space, None, "truth_excepted", &input.target_item,
                &json!({ "owner": input.target_space, "reason": exception.reason }), now,
            );
            (StatusCode::CREATED, Json(json!({ "exception": exception }))).into_response()
        }
        Err(error) => refuse(error),
    }
}

/// `POST spaces/{space}/laws/exceptions/{exception}/remove`
pub async fn unexcept(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path((space, id)): Path<(String, String)>) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    match laws::remove_exception(&mut open.store, &open.state, &identity.account, &space, &id, ACTOR, arcula_core::now()) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refuse(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportItem {
    kind: String,
    title: Option<String>,
    text: String,
    /// A note of the chain this item was lifted from.
    source_note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    items: Vec<ImportItem>,
}

/// `POST spaces/{space}/laws/import`: several items at once, each with an optional source note.
/// Nothing is invented: the caller (the owner's validated triage) supplies the items.
pub async fn import(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Import = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let mut items = Vec::new();
    for item in input.items {
        let kind = match kind_of(&item.kind) {
            Ok(kind) => kind,
            Err(response) => return response,
        };
        let source = match item.source_note.as_deref() {
            None => None,
            Some(id) => match laws::legacy_note(&open.state, &identity.account, &open.tree, &space, id) {
                Some(note) => Some(laws::source_of(&note.id, note.version)),
                None => return error_response(StatusCode::NOT_FOUND, "not_found", "A source note is not a legacy note of this branch."),
            },
        };
        items.push(NewItem { kind: Some(kind), title: item.title.unwrap_or_default(), text: item.text, source });
    }
    match laws::import_items(&mut open.store, &open.state, &open.tree, &identity.account, &space, &items, ACTOR, arcula_core::now()) {
        Ok((created, skipped)) => (StatusCode::CREATED, Json(json!({ "created": created, "skipped": skipped }))).into_response(),
        Err(error) => refuse(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Promote {
    note_id: String,
    kind: String,
    passage: String,
    title: Option<String>,
}

/// `POST spaces/{space}/laws/promote`: a passage of a legacy note becomes a law or a truth.
pub async fn promote(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>, bytes: Bytes) -> Response {
    let mut open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let input: Promote = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let kind = match kind_of(&input.kind) {
        Ok(kind) => kind,
        Err(response) => return response,
    };
    match laws::promote(
        &mut open.store, &open.state, &open.tree, &identity.account, &space, &input.note_id, kind, &input.passage,
        input.title.as_deref().unwrap_or(""), ACTOR, arcula_core::now(),
    ) {
        Ok(item) => (StatusCode::CREATED, Json(json!({ "item": item }))).into_response(),
        Err(error) => refuse(error),
    }
}

/// `GET spaces/{space}/laws/catalogue`: items of other folders that can be linked here.
pub async fn catalogue(State(state): State<BotsState>, Extension(identity): Extension<Identity>, Path(space): Path<String>) -> Response {
    let open = match open(&state, &identity, &space) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let held = laws::own(&open.state, &identity.account, &space);
    let linked: Vec<(String, String)> = held.links.iter().map(|l| (l.target_space.clone(), l.target_item.clone())).collect();
    let items: Vec<Value> = laws::catalogue(&open.state, &identity.account, &open.tree)
        .into_iter()
        .filter(|item| item.space != space && !linked.contains(&(item.space.clone(), item.id.clone())))
        .take(200)
        .map(|item| {
            json!({
                "id": item.id, "space": item.space, "space_label": label_of(&open.state, &identity.account, &item.space),
                "kind": item.kind, "title": item.title, "text": item.text,
            })
        })
        .collect();
    Json(json!({ "items": items })).into_response()
}
