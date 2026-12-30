// SPDX-License-Identifier: AGPL-3.0-only
//! Notes, tables and global search for the Scribe 2 interface, under `/api/bots/v1/`.
//!
//! * `GET  spaces/{space}/notes`                         the notes of the folder and its subtree (filters, sort, paging)
//! * `GET  spaces/{space}/notes/{note}`                  one note in full
//! * `GET  spaces/{space}/notes/{note}/history`          its versions
//! * `POST spaces/{space}/notes`                         write a note in the folder
//! * `POST spaces/{space}/notes/{note}`                  edit (a new version)
//! * `POST spaces/{space}/notes/{note}/{retire,restore,pin,tags,move}`
//! * `GET  spaces/{space}/bases`, `GET spaces/{space}/bases/{base}/rows`
//! * `GET  search`                                       notes, files, tasks and laws of the account
//!
//! Every handler runs behind the guard of [`super::web`] (credential, origin, CSRF). The caller is
//! the person of the account. A folder of another account, a retired one and an unknown one answer
//! `404`; a note outside the subtree of the folder named in the address answers `403`
//! (`outside_scope`). Writes go through the same tools as the MCP server (`remember`, `supersede`,
//! `retire`, `restore`, `pin`, `tags_set`, `move`), so the duplicate check, the content guard and
//! the journal are the ones of every other client.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use arcula_core::{Note, NoteStatus, State};
use axum::body::Bytes;
use axum::extract::{Path, Query, State as AxumState};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::api::{label_of, no_space, unavailable, visible};
use super::auth::Identity;
use super::perimeter::Tree as Perimeter;
use super::web::{error, BotsState};

const MAX_BODY: usize = 256 * 1024;
const DEFAULT_PAGE: usize = 100;
const MAX_PAGE: usize = 200;
const EXCERPT_CHARS: usize = 220;

/// Mounts the notes, tables, files and search routes on the API router (one line in `web.rs`).
pub fn mount(api: Router<BotsState>) -> Router<BotsState> {
    let api = api
        .route("/api/bots/v1/spaces/{id}/notes", get(list).post(create))
        .route(
            "/api/bots/v1/spaces/{id}/notes/{note}",
            get(read).post(edit),
        )
        .route(
            "/api/bots/v1/spaces/{id}/notes/{note}/history",
            get(history),
        )
        .route("/api/bots/v1/spaces/{id}/notes/{note}/retire", post(retire))
        .route(
            "/api/bots/v1/spaces/{id}/notes/{note}/restore",
            post(restore),
        )
        .route("/api/bots/v1/spaces/{id}/notes/{note}/pin", post(pin))
        .route("/api/bots/v1/spaces/{id}/notes/{note}/tags", post(tags))
        .route("/api/bots/v1/spaces/{id}/notes/{note}/move", post(relocate))
        .route("/api/bots/v1/spaces/{id}/bases", get(bases))
        .route("/api/bots/v1/spaces/{id}/bases/{base}/rows", get(base_rows))
        .route("/api/bots/v1/search", get(search));
    super::files_routes::mount(api)
}

// ---- shared helpers -------------------------------------------------------------------------

/// The memory of the account and the perimeter of one folder (or of the whole account).
pub(super) struct Scope {
    pub store: arcula_core::Store,
    pub state: Arc<State>,
    pub account: String,
    pub tree: Perimeter,
    /// The folder named in the address; `None` for the global routes.
    pub root: Option<String>,
}

impl Scope {
    /// Whether a folder is the root or below it (any live folder on a global route).
    pub fn in_scope(&self, space: &str) -> bool {
        match &self.root {
            Some(root) => self.tree.in_subtree(root, space),
            None => self.tree.contains(space),
        }
    }

    /// The live folders of the perimeter, in name order.
    pub fn members(&self) -> Vec<String> {
        self.tree
            .spaces()
            .filter(|space| self.in_scope(space))
            .cloned()
            .collect()
    }

    pub fn label(&self, space: &str) -> String {
        label_of(&self.state, &self.account, space)
    }

    /// Labels from the top of the tree down to `space`.
    pub fn path(&self, space: &str) -> Vec<String> {
        let mut labels: Vec<String> = self
            .tree
            .ancestors(space)
            .iter()
            .rev()
            .map(|name| self.label(name))
            .collect();
        labels.push(self.label(space));
        labels
    }
}

pub(super) fn open(
    state: &BotsState,
    identity: &Identity,
    root: Option<&str>,
) -> Result<Scope, Response> {
    let store = state
        .app
        .memory(&identity.account)
        .ok_or_else(unavailable)?;
    let replayed = store.state().map_err(|_| unavailable())?;
    let spaces = visible(&replayed, &identity.account);
    if let Some(root) = root {
        if !spaces.contains_key(root) {
            return Err(no_space());
        }
    }
    Ok(Scope {
        tree: Perimeter::new(&spaces),
        store,
        state: replayed,
        account: identity.account.clone(),
        root: root.map(str::to_string),
    })
}

pub(super) fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    error(status, code, message)
}

pub(super) fn outside() -> Response {
    failure(
        StatusCode::FORBIDDEN,
        "outside_scope",
        "That item is outside the folder.",
    )
}

pub(super) fn parse<T: for<'de> Deserialize<'de>>(bytes: &Bytes) -> Result<T, Response> {
    if bytes.len() > MAX_BODY {
        return Err(failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "The request is too large.",
        ));
    }
    let bytes: &[u8] = if bytes.is_empty() { b"{}" } else { bytes };
    serde_json::from_slice(bytes).map_err(|_| {
        failure(
            StatusCode::BAD_REQUEST,
            "invalid",
            "The request body is not the expected JSON.",
        )
    })
}

/// Lower case, accents and ligatures removed: the form two texts are compared in.
pub(super) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ñ' | 'ń' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' | 'ū' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'š' | 'ś' => out.push('s'),
            'ž' | 'ź' | 'ż' => out.push('z'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            '’' | '‘' => out.push('\''),
            '\u{0300}'..='\u{036f}' => {}
            other => out.push(other),
        }
    }
    out
}

/// Every word of the query, folded, appears in the folded text.
pub(super) fn matches(folded_text: &str, words: &[String]) -> bool {
    words.iter().all(|word| folded_text.contains(word.as_str()))
}

pub(super) fn words_of(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_string).collect()
}

fn live(note: &Note) -> bool {
    matches!(note.status, NoteStatus::Active | NoteStatus::Confirmed)
}

fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_string(),
    }
}

fn title_of(note: &Note) -> String {
    let shown = crate::site::display_title(&note.title, &note.body);
    if !shown.trim().is_empty() {
        return cut(shown.trim(), 600);
    }
    let first = note
        .body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    cut(first.trim_start_matches('#').trim(), 600)
}

/// The body without its first line, on one line, for the list.
fn excerpt_of(note: &Note) -> String {
    let mut lines = note
        .body
        .lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty());
    lines.next();
    let rest: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
    let flat = rest
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    cut(flat.trim_start_matches('#').trim(), EXCERPT_CHARS)
}

fn summary(scope: &Scope, note: &Note) -> Value {
    json!({
        "id": note.id,
        "space": note.space,
        "space_label": scope.label(&note.space),
        "title": title_of(note),
        "excerpt": excerpt_of(note),
        "tags": note.tags,
        "pinned": note.pinned,
        "version": note.version,
        "status": if live(note) { "active" } else { "retired" },
        "created_at": note.created_at,
        "updated_at": note.updated_at,
        "length": note.body.chars().count(),
    })
}

fn full(scope: &Scope, note: &Note) -> Value {
    let mut value = summary(scope, note);
    value["body"] = json!(note.body);
    value["links"] = json!(note.links);
    value["source"] = json!(note.source);
    value["replaces"] = json!(note.replaces);
    // Versions kept in place, plus the notes this one replaced (an edit may start a new note).
    let mut earlier = 0usize;
    let mut cursor = note.replaces.clone();
    let mut seen = BTreeSet::new();
    while let Some(previous) = cursor {
        if !seen.insert(previous.clone()) {
            break;
        }
        match scope.state.note(&scope.account, &note.space, &previous) {
            Some(older) => {
                earlier += older.history.len() + 1;
                cursor = older.replaces.clone();
            }
            None => break,
        }
    }
    value["versions"] = json!(earlier + note.history.len() + 1);
    value["path"] = json!(scope.path(&note.space));
    value
}

/// The copy of a note inside the perimeter. A moved note exists as a retracted copy where it was.
fn find_note<'a>(scope: &'a Scope, id: &str, retired: bool) -> Result<&'a Note, Response> {
    let mut found: Option<&Note> = None;
    let mut elsewhere = false;
    for note in scope.state.notes.values() {
        if note.account != scope.account || note.id != id {
            continue;
        }
        if !scope.tree.contains(&note.space) {
            continue;
        }
        if !scope.in_scope(&note.space) {
            elsewhere = true;
            continue;
        }
        let wanted = if retired {
            note.status == NoteStatus::Retracted
        } else {
            live(note)
        };
        if wanted && found.is_none_or(|best| note.last_seq > best.last_seq) {
            found = Some(note);
        }
    }
    match found {
        Some(note) => Ok(note),
        None if elsewhere => Err(outside()),
        None => Err(failure(StatusCode::NOT_FOUND, "not_found", "Unknown note.")),
    }
}

/// The live note that replaced `id` (an edit may start a new note), inside the perimeter.
fn successor<'a>(scope: &'a Scope, id: &str) -> Option<&'a Note> {
    scope
        .state
        .notes
        .values()
        .filter(|note| {
            note.account == scope.account
                && live(note)
                && scope.in_scope(&note.space)
                && note.replaces.as_deref() == Some(id)
        })
        .max_by_key(|note| note.last_seq)
}

/// A live copy first, then a retired one, then the note that replaced it (an old link keeps
/// working); a note that exists only outside the perimeter is `403`.
fn find_any<'a>(scope: &'a Scope, id: &str) -> Result<&'a Note, Response> {
    match find_note(scope, id, false) {
        Ok(note) => Ok(note),
        Err(first) => match find_note(scope, id, true) {
            Ok(note) => Ok(note),
            Err(second) => {
                if first.status() == StatusCode::FORBIDDEN {
                    return Err(first);
                }
                successor(scope, id).ok_or(second)
            }
        },
    }
}

fn tool_error(detail: &str) -> Response {
    let lower = detail.to_lowercase();
    if lower.contains("personal data") {
        failure(StatusCode::UNPROCESSABLE_ENTITY, "personal_data", detail)
    } else if lower.contains("not found") || lower.contains("not_found") {
        failure(StatusCode::NOT_FOUND, "not_found", detail)
    } else if lower.contains("space_not_allowed") || lower.contains("not allowed") {
        failure(StatusCode::FORBIDDEN, "forbidden", detail)
    } else {
        failure(StatusCode::CONFLICT, "refused", detail)
    }
}

/// Runs one of the memory tools as the person of the account.
fn run(state: &BotsState, account: &str, tool: &str, arguments: Value) -> Result<Value, Response> {
    let auth = arcula_core::KeyAuth::local(account);
    crate::mcp::run_tool(&state.app, &auth, tool, arguments).map_err(|detail| tool_error(&detail))
}

/// The note as it is now, after a write.
fn fresh(state: &BotsState, identity: &Identity, root: &str, id: &str) -> Response {
    match open(state, identity, Some(root)) {
        Ok(scope) => match find_any(&scope, id) {
            Ok(note) => Json(json!({ "note": full(&scope, note) })).into_response(),
            // Moved out of the folder: the write succeeded, the note just left.
            Err(_) => Json(json!({ "note": null })).into_response(),
        },
        Err(response) => response,
    }
}

// ---- notes ----------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct NotesQuery {
    q: Option<String>,
    /// Comma separated; a note must carry every one.
    tags: Option<String>,
    pinned: Option<String>,
    since: Option<i64>,
    /// `active` (default) or `retired`.
    status: Option<String>,
    /// `updated` (default), `created`, `title`.
    sort: Option<String>,
    dir: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}

/// `GET spaces/{space}/notes`
pub async fn list(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    Query(query): Query<NotesQuery>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let members: HashSet<String> = scope.members().into_iter().collect();
    let retired = query.status.as_deref() == Some("retired");
    let words = words_of(query.q.as_deref().unwrap_or(""));
    let wanted_tags: Vec<String> = query
        .tags
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect();
    let only_pinned = matches!(query.pinned.as_deref(), Some("1") | Some("true"));

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut pinned_total = 0usize;
    let mut retired_total = 0usize;
    // Every filter but the tags, so the tag list shows what else could be picked.
    let mut candidates: Vec<&Note> = Vec::new();
    for note in scope.state.notes.values() {
        if note.account != scope.account || !members.contains(&note.space) {
            continue;
        }
        if note.status == NoteStatus::Retracted {
            retired_total += 1;
        }
        if live(note) {
            *counts.entry(note.space.as_str()).or_default() += 1;
            if note.pinned {
                pinned_total += 1;
            }
        }
        let wanted = if retired {
            note.status == NoteStatus::Retracted
        } else {
            live(note)
        };
        if !wanted || (only_pinned && !note.pinned) {
            continue;
        }
        if query.since.is_some_and(|since| note.updated_at < since) {
            continue;
        }
        if !words.is_empty() {
            let haystack = fold(&format!(
                "{}\n{}\n{}",
                note.title,
                note.body,
                note.tags.join(" ")
            ));
            if !matches(&haystack, &words) {
                continue;
            }
        }
        candidates.push(note);
    }

    let mut facets: BTreeMap<&str, usize> = BTreeMap::new();
    for note in &candidates {
        for tag in &note.tags {
            *facets.entry(tag.as_str()).or_default() += 1;
        }
    }
    let mut facets: Vec<(&str, usize)> = facets.into_iter().collect();
    facets.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    facets.truncate(60);

    let mut found: Vec<&Note> = candidates
        .into_iter()
        .filter(|note| {
            wanted_tags
                .iter()
                .all(|tag| note.tags.iter().any(|own| own == tag))
        })
        .collect();
    let ascending = query.dir.as_deref() == Some("asc");
    match query.sort.as_deref() {
        Some("title") => found.sort_by_cached_key(|note| (fold(&title_of(note)), note.id.clone())),
        Some("created") => found.sort_by_key(|note| (note.created_at, note.id.clone())),
        _ => found.sort_by_key(|note| (note.updated_at, note.id.clone())),
    }
    // Title order reads upward by default, dates downward.
    let upward = match query.sort.as_deref() {
        Some("title") => query.dir.as_deref() != Some("desc"),
        _ => ascending,
    };
    if !upward {
        found.reverse();
    }
    // Pinned notes stay at the top of an unfiltered list (the sort is stable).
    if words.is_empty() && !retired {
        found.sort_by_key(|note| !note.pinned);
    }

    let total = found.len();
    let offset = query.offset.unwrap_or(0).min(total);
    let limit = query.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    let items: Vec<Value> = found
        .iter()
        .skip(offset)
        .take(limit)
        .map(|note| summary(&scope, note))
        .collect();
    Json(json!({
        "total": total,
        "offset": offset,
        "items": items,
        "tags": facets.iter().map(|(tag, count)| json!([tag, count])).collect::<Vec<_>>(),
        "counts": counts,
        "pinned_total": pinned_total,
        "retired_total": retired_total,
    }))
    .into_response()
}

/// `GET spaces/{space}/notes/{note}`
pub async fn read(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    match find_any(&scope, &id) {
        Ok(note) => Json(json!({ "note": full(&scope, note) })).into_response(),
        Err(response) => response,
    }
}

/// `GET spaces/{space}/notes/{note}/history`
pub async fn history(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let note = match find_any(&scope, &id) {
        Ok(note) => note,
        Err(response) => return response,
    };
    let mut versions: Vec<Value> = Vec::new();
    // Earlier notes this one replaced, oldest first.
    let mut chain: Vec<&Note> = Vec::new();
    let mut cursor = note.replaces.clone();
    let mut seen = BTreeSet::new();
    while let Some(previous) = cursor {
        if !seen.insert(previous.clone()) {
            break;
        }
        match scope.state.note(&scope.account, &note.space, &previous) {
            Some(older) => {
                chain.push(older);
                cursor = older.replaces.clone();
            }
            None => break,
        }
    }
    chain.reverse();
    for older in chain {
        versions.push(json!({ "version": older.version, "at": older.updated_at, "title": title_of(older), "body": older.body, "tags": older.tags, "earlier_note": older.id }));
    }
    for version in &note.history {
        versions.push(json!({ "version": version.version, "at": version.at, "title": cut(version.title.trim(), 600), "body": version.body, "tags": version.tags }));
    }
    versions.push(json!({ "version": note.version, "at": note.updated_at, "title": title_of(note), "body": note.body, "tags": note.tags, "current": true }));
    Json(json!({ "id": note.id, "versions": versions })).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    text: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    allow_personal: bool,
}

/// `POST spaces/{space}/notes` writes one note in the folder.
pub async fn create(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    bytes: Bytes,
) -> Response {
    let input: Create = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    if let Err(response) = open(&state, &identity, Some(&space)) {
        return response;
    }
    if input.text.trim().is_empty() {
        let body = json!({ "error": { "code": "invalid", "message": "The note is empty.", "field": "text" } });
        return (StatusCode::BAD_REQUEST, Json(body)).into_response();
    }
    let arguments = json!({ "space": space, "text": input.text, "tags": input.tags, "allow_personal": input.allow_personal });
    match run(&state, &identity.account, "remember", arguments) {
        Ok(result) => {
            let outcome = result["outcome"].as_str().unwrap_or("created").to_string();
            let id = result["fact"]["id"]
                .as_str()
                .or_else(|| result["existing_id"].as_str())
                .unwrap_or("")
                .to_string();
            let status = if outcome == "duplicate" {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            (status, Json(json!({ "outcome": outcome, "id": id, "matches": result["matches"], "warnings": result["warnings"] }))).into_response()
        }
        Err(response) => response,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    text: String,
    reason: String,
    tags: Option<Vec<String>>,
    expected_version: Option<u32>,
    #[serde(default)]
    allow_personal: bool,
}

/// `POST spaces/{space}/notes/{note}` writes a new version of the note.
pub async fn edit(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let input: Edit = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    {
        let scope = match open(&state, &identity, Some(&space)) {
            Ok(scope) => scope,
            Err(response) => return response,
        };
        if let Err(response) = find_note(&scope, &id, false) {
            // Replaced since the page read it: say so, with the note that took its place.
            if let Some(newer) = successor(&scope, &id) {
                let body = json!({ "error": { "code": "conflict", "message": "The note changed meanwhile." }, "current": { "id": newer.id } });
                return (StatusCode::CONFLICT, Json(body)).into_response();
            }
            return response;
        }
    }
    if input.text.trim().is_empty() {
        let body = json!({ "error": { "code": "invalid", "message": "The note is empty.", "field": "text" } });
        return (StatusCode::BAD_REQUEST, Json(body)).into_response();
    }
    let mut arguments = json!({ "id": id, "text": input.text, "reason": input.reason, "allow_personal": input.allow_personal });
    if let Some(tags) = input.tags {
        arguments["tags"] = json!(tags);
    }
    if let Some(version) = input.expected_version {
        arguments["expected_version"] = json!(version);
    }
    match run(&state, &identity.account, "supersede", arguments) {
        Ok(result) if result["outcome"] == json!("conflict") => {
            let body = json!({ "error": { "code": "conflict", "message": "The note changed meanwhile." }, "current": result["current"] });
            (StatusCode::CONFLICT, Json(body)).into_response()
        }
        Ok(result) => {
            let new_id = result["fact"]["id"].as_str().unwrap_or(&id).to_string();
            fresh(&state, &identity, &space, &new_id)
        }
        Err(response) => response,
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Reason {
    reason: String,
}

/// `POST spaces/{space}/notes/{note}/retire`
pub async fn retire(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let input: Reason = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    {
        let scope = match open(&state, &identity, Some(&space)) {
            Ok(scope) => scope,
            Err(response) => return response,
        };
        if let Err(response) = find_note(&scope, &id, false) {
            return response;
        }
    }
    let reason = if input.reason.trim().is_empty() {
        "Retired from the workspace"
    } else {
        input.reason.trim()
    };
    match run(
        &state,
        &identity.account,
        "retire",
        json!({ "id": id, "reason": reason }),
    ) {
        Ok(_) => Json(json!({ "ok": true, "id": id })).into_response(),
        Err(response) => response,
    }
}

/// `POST spaces/{space}/notes/{note}/restore`
pub async fn restore(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
) -> Response {
    {
        let scope = match open(&state, &identity, Some(&space)) {
            Ok(scope) => scope,
            Err(response) => return response,
        };
        if let Err(response) = find_note(&scope, &id, true) {
            return response;
        }
    }
    match run(&state, &identity.account, "restore", json!({ "id": id })) {
        Ok(_) => fresh(&state, &identity, &space, &id),
        Err(response) => response,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    pinned: bool,
}

/// `POST spaces/{space}/notes/{note}/pin`
pub async fn pin(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let input: Pin = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    {
        let scope = match open(&state, &identity, Some(&space)) {
            Ok(scope) => scope,
            Err(response) => return response,
        };
        if let Err(response) = find_note(&scope, &id, false) {
            return response;
        }
    }
    match run(
        &state,
        &identity.account,
        "pin",
        json!({ "id": id, "pinned": input.pinned }),
    ) {
        Ok(_) => fresh(&state, &identity, &space, &id),
        Err(response) => response,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tags {
    tags: Vec<String>,
}

/// `POST spaces/{space}/notes/{note}/tags` replaces the whole list.
pub async fn tags(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let input: Tags = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    {
        let scope = match open(&state, &identity, Some(&space)) {
            Ok(scope) => scope,
            Err(response) => return response,
        };
        if let Err(response) = find_note(&scope, &id, false) {
            return response;
        }
    }
    match run(
        &state,
        &identity.account,
        "tags_set",
        json!({ "id": id, "tags": input.tags }),
    ) {
        Ok(result) => {
            // The tools may normalise a tag (alias, look-alike): say so, the page shows it.
            let note = open(&state, &identity, Some(&space))
                .ok()
                .and_then(|scope| {
                    find_note(&scope, &id, false)
                        .ok()
                        .map(|note| full(&scope, note))
                });
            Json(json!({ "note": note, "warnings": result["warnings"], "normalized": result["tags_normalized"] })).into_response()
        }
        Err(response) => response,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Relocate {
    to: String,
    #[serde(default)]
    allow_personal: bool,
}

/// `POST spaces/{space}/notes/{note}/move`. The destination is any live folder of the account.
pub async fn relocate(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let input: Relocate = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    {
        let scope = match open(&state, &identity, Some(&space)) {
            Ok(scope) => scope,
            Err(response) => return response,
        };
        if let Err(response) = find_note(&scope, &id, false) {
            return response;
        }
        if !scope.tree.contains(&input.to) {
            return failure(
                StatusCode::NOT_FOUND,
                "not_found",
                "Unknown destination folder.",
            );
        }
    }
    let arguments =
        json!({ "ids": [id], "to_space": input.to, "allow_personal": input.allow_personal });
    match run(&state, &identity.account, "move", arguments) {
        Ok(result) => Json(json!({ "ok": true, "to": input.to, "warnings": result["warnings"] }))
            .into_response(),
        Err(response) => response,
    }
}

// ---- tables ---------------------------------------------------------------------------------

/// `GET spaces/{space}/bases`: the tables of the folder and its subtree.
pub async fn bases(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let mut items: Vec<Value> = scope
        .state
        .live_bases(&scope.account)
        .filter(|base| scope.in_scope(&base.space) && !base.is_view)
        .map(|base| {
            json!({
                "id": base.id,
                "name": base.name,
                "space": base.space,
                "space_label": scope.label(&base.space),
                "columns": base.columns.iter().map(|column| json!({ "name": column.name, "kind": column.kind })).collect::<Vec<_>>(),
                "rows": base.active_count(),
                "created_at": base.created_at,
            })
        })
        .collect();
    items.sort_by_key(|item| fold(item["name"].as_str().unwrap_or("")));
    Json(json!({ "items": items })).into_response()
}

#[derive(Deserialize, Default)]
pub struct RowsQuery {
    offset: Option<usize>,
    limit: Option<usize>,
}

/// `GET spaces/{space}/bases/{base}/rows`: the active rows as text, in column order.
pub async fn base_rows(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    Query(query): Query<RowsQuery>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let Some(base) = scope
        .state
        .live_bases(&scope.account)
        .find(|base| base.id == id && !base.is_view)
    else {
        return failure(StatusCode::NOT_FOUND, "not_found", "Unknown table.");
    };
    if !scope.in_scope(&base.space) {
        return outside();
    }
    let total = base.rows.len();
    let offset = query.offset.unwrap_or(0).min(total);
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let rows: Vec<&Vec<String>> = base.rows.iter().skip(offset).take(limit).collect();
    Json(json!({
        "id": base.id,
        "name": base.name,
        "columns": base.columns.iter().map(|column| json!({ "name": column.name, "kind": column.kind })).collect::<Vec<_>>(),
        "total": total,
        "offset": offset,
        "rows": rows,
    }))
    .into_response()
}

// ---- search ---------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct SearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

fn place(scope: &Scope, space: &str) -> String {
    let path = scope.path(space);
    let tail: Vec<&String> = path
        .iter()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    tail.iter()
        .map(|label| label.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// `GET search?q=`: notes, files, tasks and laws of the whole account, accents ignored.
pub async fn search(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Query(query): Query<SearchQuery>,
) -> Response {
    let scope = match open(&state, &identity, None) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let words = words_of(query.q.as_deref().unwrap_or(""));
    if words.is_empty() {
        return Json(json!({ "notes": [], "files": [], "tasks": [], "laws": [] })).into_response();
    }
    let limit = query.limit.unwrap_or(8).clamp(1, 20);

    // Notes: a title hit comes before a body hit, then the most recent.
    let mut notes: Vec<(u8, i64, &Note)> = Vec::new();
    for note in scope.state.notes.values() {
        if note.account != scope.account || !live(note) || !scope.tree.contains(&note.space) {
            continue;
        }
        let title = fold(&note.title);
        let rank = if matches(&title, &words) {
            0
        } else if matches(
            &fold(&format!(
                "{}\n{}\n{}",
                note.title,
                note.body,
                note.tags.join(" ")
            )),
            &words,
        ) {
            1
        } else {
            continue;
        };
        notes.push((rank, -note.updated_at, note));
    }
    notes.sort_by_key(|(rank, at, note)| (*rank, *at, note.id.clone()));
    let notes: Vec<Value> = notes
        .iter()
        .take(limit)
        .map(|(_, _, note)| json!({ "id": note.id, "space": note.space, "title": title_of(note), "place": place(&scope, &note.space) }))
        .collect();

    let mut files: Vec<&arcula_core::FileRecord> = scope
        .state
        .files
        .values()
        .filter(|file| {
            file.account == scope.account
                && file.status == arcula_core::FileStatus::Active
                && scope.tree.contains(&file.space)
        })
        .filter(|file| matches(&fold(&file.name), &words))
        .collect();
    files.sort_by_key(|file| std::cmp::Reverse((file.created_at, file.seq)));
    let files: Vec<Value> = files
        .iter()
        .take(limit)
        .map(|file| json!({ "id": file.id, "space": file.space, "name": file.name, "mime": file.mime, "place": place(&scope, &file.space) }))
        .collect();

    let all: Vec<String> = scope.tree.spaces().cloned().collect();
    let tasks: Vec<Value> = scope
        .store
        .tickets_in(&scope.account, &all, None, true, 500, arcula_core::now())
        .map(|tickets| {
            tickets
                .iter()
                .filter(|ticket| matches(&fold(&format!("{} {}", ticket.title, ticket.body)), &words))
                .take(limit)
                .map(|ticket| json!({ "id": ticket.id, "space": ticket.space, "title": ticket.title, "state": ticket.state.as_str(), "place": place(&scope, &ticket.space) }))
                .collect()
        })
        .unwrap_or_default();

    let mut laws: Vec<Value> = Vec::new();
    'spaces: for space in &all {
        for item in arcula_core::laws::own(&scope.state, &scope.account, space).items {
            if matches(&fold(&format!("{} {}", item.title, item.text)), &words) {
                let shown = if item.title.trim().is_empty() {
                    item.text.clone()
                } else {
                    item.title.clone()
                };
                laws.push(json!({ "id": item.id, "space": space, "kind": item.kind.as_str(), "title": cut(shown.trim(), 300), "place": place(&scope, space) }));
                if laws.len() >= limit {
                    break 'spaces;
                }
            }
        }
    }
    Json(json!({ "notes": notes, "files": files, "tasks": tasks, "laws": laws })).into_response()
}

#[cfg(test)]
mod tests {
    use super::{fold, matches, words_of};

    #[test]
    fn folding_ignores_case_accents_and_ligatures() {
        assert_eq!(fold("Éléphant ÇA"), "elephant ca");
        assert_eq!(fold("Cœur d’été"), "coeur d'ete");
        assert_eq!(fold("Straße"), "strasse");
        assert_eq!(fold("e\u{301}te\u{301}"), "ete");
    }

    #[test]
    fn every_word_must_appear() {
        let text = fold("Réunion du jardin potager");
        assert!(matches(&text, &words_of("JARDIN reunion")));
        assert!(!matches(&text, &words_of("jardin cuisine")));
    }
}
