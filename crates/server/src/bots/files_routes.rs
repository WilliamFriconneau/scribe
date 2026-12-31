// SPDX-License-Identifier: AGPL-3.0-only
//! Files of the Scribe 2 interface, under `/api/bots/v1/` (#290).
//!
//! * `GET  spaces/{space}/files`                       sub-folders and files of one level of the subtree, or a search
//! * `POST spaces/{space}/files?name=&in=&replace=`    upload (the body is the file)
//! * `GET  spaces/{space}/files/{file}`                one file (a deep link from the search)
//! * `GET  spaces/{space}/files/{file}/content`        the bytes (`?download=1` forces a download)
//! * `POST spaces/{space}/files/{file}/{rename,move,trash,restore}`
//! * `GET  spaces/{space}/code`                        the code map of a folder linked to a repository
//! * `GET  files`, `GET files/{file}/content`          the explicit global view of every file
//!
//! The perimeter is enforced here, not in the page: a folder named in `in`, a file or a move
//! destination outside the subtree of `{space}` answers `403 outside_scope`. Writes reuse the
//! `file_put` tool; a rename, a move and an undo append the same journal events as a stored file
//! (same identifier, content kept under its hash, nothing erased).

use std::collections::BTreeMap;

use arcula_core::{EventKind, FileRecord, FileStatus, NewEvent};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State as AxumState};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};

use super::api::unavailable;
use super::attachments::{attachment_mime, MAX_ATTACHMENT_BYTES};
use super::auth::Identity;
use super::memory_routes::{failure, fold, matches, open, outside, parse, words_of, Scope};
use super::web::BotsState;

const MAX_UPLOAD: usize = 64 * 1024 * 1024;
const DEFAULT_PAGE: usize = 200;
const MAX_PAGE: usize = 1000;
const ACTOR: &str = "workspace";

pub fn mount(api: Router<BotsState>) -> Router<BotsState> {
    api.route(
        "/api/bots/v1/spaces/{id}/files",
        get(list)
            .post(upload)
            .layer(DefaultBodyLimit::max(MAX_UPLOAD + 1024)),
    )
    .route(
        "/api/bots/v1/spaces/{id}/attachments",
        post(upload_attachment).layer(DefaultBodyLimit::max(MAX_ATTACHMENT_BYTES as usize + 1024)),
    )
    .route("/api/bots/v1/spaces/{id}/files/{file}", get(one))
    .route(
        "/api/bots/v1/spaces/{id}/files/{file}/content",
        get(content),
    )
    .route("/api/bots/v1/spaces/{id}/files/{file}/rename", post(rename))
    .route("/api/bots/v1/spaces/{id}/files/{file}/move", post(relocate))
    .route("/api/bots/v1/spaces/{id}/files/{file}/trash", post(trash))
    .route(
        "/api/bots/v1/spaces/{id}/files/{file}/restore",
        post(restore),
    )
    .route("/api/bots/v1/spaces/{id}/code", get(code))
    .route("/api/bots/v1/files", get(all_files))
    .route("/api/bots/v1/files/{file}/content", get(all_content))
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_lowercase())
        .unwrap_or_default()
}

/// What the page draws a file as.
fn kind_of(file: &FileRecord) -> &'static str {
    let ext = extension(&file.name);
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "svg" => "image",
        "pdf" => "pdf",
        "stl" | "obj" | "gltf" | "glb" | "3mf" => "model",
        "txt" | "md" | "csv" | "tsv" | "json" | "log" | "xml" | "yaml" | "yml" | "toml" | "ini"
        | "rs" | "js" | "ts" | "py" | "css" | "html" | "sh" | "sql" => "text",
        "zip" | "gz" | "tar" | "7z" => "archive",
        "mp3" | "wav" | "m4a" | "ogg" | "flac" => "audio",
        "mp4" | "mov" | "webm" | "mkv" => "video",
        _ if file.mime.starts_with("image/") => "image",
        _ if file.mime.starts_with("text/") => "text",
        _ => "other",
    }
}

fn info(scope: &Scope, file: &FileRecord) -> Value {
    json!({
        "id": file.id,
        "space": file.space,
        "space_label": scope.label(&file.space),
        "path": scope.path(&file.space),
        "name": file.name,
        "mime": file.mime,
        "kind": kind_of(file),
        "size": file.size,
        "created_at": file.created_at,
        "note": file.note,
        "attachment": file.note.is_some(),
        "status": file.status.as_str(),
    })
}

fn valid_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.chars().count() <= 255
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

/// The record of a file, whatever its status, inside the perimeter.
fn find<'a>(scope: &'a Scope, id: &str, status: FileStatus) -> Result<&'a FileRecord, Response> {
    let mut found: Option<&FileRecord> = None;
    let mut elsewhere = false;
    for file in scope.state.files.values() {
        if file.account != scope.account || file.id != id || !scope.tree.contains(&file.space) {
            continue;
        }
        if !scope.in_scope(&file.space) {
            elsewhere = elsewhere || file.status == status;
            continue;
        }
        if file.status == status && found.is_none_or(|best| file.seq > best.seq) {
            found = Some(file);
        }
    }
    match found {
        Some(file) => Ok(file),
        None if elsewhere => Err(outside()),
        None => Err(failure(StatusCode::NOT_FOUND, "not_found", "Unknown file.")),
    }
}

#[derive(Deserialize, Default)]
pub struct FilesQuery {
    q: Option<String>,
    #[serde(rename = "in")]
    within: Option<String>,
    sort: Option<String>,
    dir: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}

fn sort_files(files: &mut Vec<&FileRecord>, sort: Option<&str>, dir: Option<&str>) {
    match sort {
        Some("name") => files.sort_by_cached_key(|file| (fold(&file.name), file.seq)),
        Some("size") => files.sort_by_key(|file| (file.size, file.seq)),
        Some("type") => files.sort_by_cached_key(|file| (extension(&file.name), fold(&file.name))),
        _ => files.sort_by_key(|file| (file.created_at, file.seq)),
    }
    // Names and types read upward, dates and sizes downward, unless asked otherwise.
    let upward_by_default = matches!(sort, Some("name") | Some("type"));
    let upward = match dir {
        Some("asc") => true,
        Some("desc") => false,
        _ => upward_by_default,
    };
    if !upward {
        files.reverse();
    }
}

/// `GET spaces/{space}/files`
pub async fn list(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    Query(query): Query<FilesQuery>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let here = query
        .within
        .clone()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| space.clone());
    if !scope.in_scope(&here) {
        return outside();
    }
    let words = words_of(query.q.as_deref().unwrap_or(""));
    let below: Vec<String> = scope
        .tree
        .spaces()
        .filter(|name| scope.tree.in_subtree(&here, name))
        .cloned()
        .collect();
    let below_set: std::collections::HashSet<&str> = below.iter().map(String::as_str).collect();

    // Files per folder of the subtree, for the counters of the sub-folders.
    let mut per_space: BTreeMap<&str, usize> = BTreeMap::new();
    let mut files: Vec<&FileRecord> = Vec::new();
    for file in scope.state.files.values() {
        if file.account != scope.account
            || file.status != FileStatus::Active
            || !below_set.contains(file.space.as_str())
        {
            continue;
        }
        *per_space.entry(file.space.as_str()).or_default() += 1;
        let wanted = if words.is_empty() {
            file.space == here
        } else {
            matches(&fold(&file.name), &words)
        };
        if wanted {
            files.push(file);
        }
    }
    sort_files(&mut files, query.sort.as_deref(), query.dir.as_deref());

    let mut folders: Vec<Value> = Vec::new();
    for child in scope.tree.children_of(&here) {
        if !words.is_empty() && !matches(&fold(&scope.label(&child)), &words) {
            continue;
        }
        let total: usize = scope
            .tree
            .spaces()
            .filter(|name| scope.tree.in_subtree(&child, name))
            .map(|name| per_space.get(name.as_str()).copied().unwrap_or(0))
            .sum();
        folders.push(json!({ "id": child, "label": scope.label(&child), "files": total }));
    }
    folders.sort_by_key(|folder| fold(folder["label"].as_str().unwrap_or("")));

    let total = files.len();
    let offset = query.offset.unwrap_or(0).min(total);
    let limit = query.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    let trail: Vec<Value> = {
        let mut chain = vec![here.clone()];
        chain.extend(scope.tree.ancestors(&here));
        chain.reverse();
        chain
            .iter()
            .skip_while(|name| **name != space)
            .map(|name| json!({ "id": name, "label": scope.label(name) }))
            .collect()
    };
    Json(json!({
        "here": here,
        "trail": trail,
        "folders": folders,
        "files": files.iter().skip(offset).take(limit).map(|file| info(&scope, file)).collect::<Vec<_>>(),
        "total": total,
        "offset": offset,
        "searching": !words.is_empty(),
    }))
    .into_response()
}

#[derive(Deserialize, Default)]
pub struct UploadQuery {
    name: String,
    #[serde(rename = "in")]
    within: Option<String>,
    replace: Option<String>,
}

/// `POST spaces/{space}/files?name=&in=`
pub async fn upload(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let target = query
        .within
        .clone()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| space.clone());
    if !scope.in_scope(&target) {
        return outside();
    }
    if !valid_name(&query.name) {
        return failure(
            StatusCode::BAD_REQUEST,
            "invalid",
            "A file name must be a plain name.",
        );
    }
    if body.is_empty() {
        return failure(StatusCode::BAD_REQUEST, "invalid", "The file is empty.");
    }
    if body.len() > MAX_UPLOAD {
        return failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "The file is too large.",
        );
    }
    let mime = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream");
    let mut arguments = json!({
        "space": target,
        "name": query.name.trim(),
        "mime": mime,
        "base64": base64::engine::general_purpose::STANDARD.encode(&body),
    });
    if matches!(query.replace.as_deref(), Some("1") | Some("true")) {
        arguments["replace"] = json!(true);
    }
    let auth = arcula_core::KeyAuth::local(&identity.account);
    match crate::mcp::run_tool(&state.app, &auth, "file_put", arguments) {
        Ok(result) => {
            let id = result["id"].as_str().unwrap_or("").to_string();
            let file = open(&state, &identity, Some(&space))
                .ok()
                .and_then(|fresh| {
                    find(&fresh, &id, FileStatus::Active)
                        .ok()
                        .map(|file| info(&fresh, file))
                });
            (StatusCode::CREATED, Json(json!({ "file": file, "id": id }))).into_response()
        }
        Err(detail) => {
            let code = if detail.contains("quota") {
                StatusCode::INSUFFICIENT_STORAGE
            } else {
                StatusCode::BAD_REQUEST
            };
            failure(code, "refused", &detail)
        }
    }
}

#[derive(Deserialize, Default)]
pub struct AttachmentQuery {
    name: String,
}

/// `POST spaces/{space}/attachments?name=`: upload a chat attachment into the folder.
pub async fn upload_attachment(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
    Query(query): Query<AttachmentQuery>,
    body: Bytes,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    if !scope.in_scope(&space) {
        return outside();
    }
    if !valid_name(&query.name) {
        return failure(
            StatusCode::BAD_REQUEST,
            "invalid",
            "A file name must be a plain name.",
        );
    }
    let Some(mime) = attachment_mime(&query.name) else {
        return failure(
            StatusCode::BAD_REQUEST,
            "unsupported_type",
            "This type of file cannot be attached.",
        );
    };
    if body.is_empty() {
        return failure(StatusCode::BAD_REQUEST, "invalid", "The file is empty.");
    }
    if body.len() as u64 > MAX_ATTACHMENT_BYTES {
        return failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "The file is too large (10 MB maximum).",
        );
    }
    let arguments = json!({
        "space": space,
        "name": query.name.trim(),
        "mime": mime,
        "base64": base64::engine::general_purpose::STANDARD.encode(&body),
    });
    let auth = arcula_core::KeyAuth::local(&identity.account);
    match crate::mcp::run_tool(&state.app, &auth, "file_put", arguments) {
        Ok(result) => {
            let id = result["id"].as_str().unwrap_or("").to_string();
            let file = open(&state, &identity, Some(&space))
                .ok()
                .and_then(|fresh| {
                    find(&fresh, &id, FileStatus::Active)
                        .ok()
                        .map(|file| info(&fresh, file))
                });
            (StatusCode::CREATED, Json(json!({ "file": file, "id": id }))).into_response()
        }
        Err(detail) => {
            let code = if detail.contains("quota") {
                StatusCode::INSUFFICIENT_STORAGE
            } else if detail.contains("too large") {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            failure(code, "refused", &detail)
        }
    }
}

fn inline_type(file: &FileRecord) -> Option<&'static str> {
    match extension(&file.name).as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "avif" => Some("image/avif"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "pdf" => Some("application/pdf"),
        _ if kind_of(file) == "text" => Some("text/plain; charset=utf-8"),
        _ => None,
    }
}

fn bytes_of(state: &BotsState, scope: &Scope, file: &FileRecord, download: bool) -> Response {
    let blob = match crate::files::read_blob(&state.app, &scope.account, &file.sha256) {
        Ok(blob) => blob,
        Err(_) => {
            return failure(
                StatusCode::NOT_FOUND,
                "missing",
                "The content of this file is missing.",
            )
        }
    };
    let shown = if download { None } else { inline_type(file) };
    let (kind, disposition) = match shown {
        Some(kind) => (kind.to_string(), "inline".to_string()),
        None => (
            "application/octet-stream".to_string(),
            format!(
                "attachment; filename*=UTF-8''{}",
                crate::ui::enc(&file.name)
            ),
        ),
    };
    let mut response = (StatusCode::OK, blob).into_response();
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, kind),
        (header::CONTENT_DISPOSITION, disposition),
        (header::CACHE_CONTROL, "private, no-store".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        // A PDF viewer cannot run inside a sandboxed document; every other type is sandboxed.
        (
            header::CONTENT_SECURITY_POLICY,
            if file.name.to_lowercase().ends_with(".pdf") && !download {
                "default-src 'none'; style-src 'unsafe-inline'; img-src data:".to_string()
            } else {
                "sandbox; default-src 'none'; img-src data:; style-src 'unsafe-inline'".to_string()
            },
        ),
    ] {
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.insert(name, value);
        }
    }
    response
}

/// `GET spaces/{space}/files/{file}`
pub async fn one(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    match find(&scope, &id, FileStatus::Active) {
        Ok(file) => Json(json!({ "file": info(&scope, file) })).into_response(),
        Err(response) => response,
    }
}

#[derive(Deserialize, Default)]
pub struct ContentQuery {
    download: Option<String>,
}

/// `GET spaces/{space}/files/{file}/content`
pub async fn content(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    Query(query): Query<ContentQuery>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    match find(&scope, &id, FileStatus::Active) {
        Ok(file) => bytes_of(&state, &scope, file, query.download.is_some()),
        Err(response) => response,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    name: String,
}

/// The journal event that stores a record again, keeping its identifier, its date and its content.
fn stored(file: &FileRecord, space: &str, name: &str) -> NewEvent {
    let mut payload = json!({ "id": file.id, "name": name, "mime": file.mime, "size": file.size, "sha256": file.sha256 });
    if let Some(preview) = &file.preview {
        payload["preview"] = json!(preview);
    }
    if let Some(note) = &file.note {
        payload["note"] = json!(note);
    }
    NewEvent {
        account: file.account.clone(),
        space: space.to_string(),
        kind: EventKind::FileStored,
        at: file.created_at,
        actor: ACTOR.to_string(),
        payload,
    }
}

fn retired(file: &FileRecord, reason: &str) -> NewEvent {
    NewEvent {
        account: file.account.clone(),
        space: file.space.clone(),
        kind: EventKind::FileRetired,
        at: arcula_core::now(),
        actor: ACTOR.to_string(),
        payload: json!({ "id": file.id, "reason": reason }),
    }
}

fn taken(scope: &Scope, space: &str, name: &str, except: &str) -> bool {
    scope.state.files.values().any(|file| {
        file.account == scope.account
            && file.space == space
            && file.status == FileStatus::Active
            && file.name == name
            && file.id != except
    })
}

fn commit(
    state: &BotsState,
    mut scope: Scope,
    events: Vec<NewEvent>,
    space: &str,
    id: &str,
    identity: &Identity,
) -> Response {
    let account = scope.account.clone();
    let done = state
        .app
        .with_account_lock(&account, || scope.store.append_batch(events));
    match done {
        Some(Ok(_)) => {
            let fresh = open(state, identity, Some(space));
            let file = fresh.ok().and_then(|fresh| {
                let record = fresh
                    .state
                    .files
                    .values()
                    .filter(|file| {
                        file.account == fresh.account
                            && file.id == id
                            && file.status == FileStatus::Active
                    })
                    .max_by_key(|file| file.seq)?;
                Some(info(&fresh, record))
            });
            Json(json!({ "file": file })).into_response()
        }
        _ => unavailable(),
    }
}

/// `POST spaces/{space}/files/{file}/rename`
pub async fn rename(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Response {
    let input: Rename = match parse(&bytes) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let file = match find(&scope, &id, FileStatus::Active) {
        Ok(file) => file.clone(),
        Err(response) => return response,
    };
    let name = input.name.trim().to_string();
    if !valid_name(&name) {
        return failure(
            StatusCode::BAD_REQUEST,
            "invalid",
            "A file name must be a plain name.",
        );
    }
    if taken(&scope, &file.space, &name, &file.id) {
        return failure(
            StatusCode::CONFLICT,
            "name_taken",
            "A file with that name exists in this folder.",
        );
    }
    let event = stored(&file, &file.space, &name);
    commit(&state, scope, vec![event], &space, &id, &identity)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Relocate {
    to: String,
}

/// `POST spaces/{space}/files/{file}/move`. The destination must be inside the same subtree.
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
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let file = match find(&scope, &id, FileStatus::Active) {
        Ok(file) => file.clone(),
        Err(response) => return response,
    };
    if !scope.in_scope(&input.to) {
        return outside();
    }
    if input.to == file.space {
        return failure(
            StatusCode::BAD_REQUEST,
            "invalid",
            "The file is already in that folder.",
        );
    }
    if taken(&scope, &input.to, &file.name, &file.id) {
        return failure(
            StatusCode::CONFLICT,
            "name_taken",
            "A file with that name exists in the destination.",
        );
    }
    let events = vec![
        stored(&file, &input.to, &file.name),
        retired(&file, "moved"),
    ];
    commit(&state, scope, events, &space, &id, &identity)
}

/// `POST spaces/{space}/files/{file}/trash`: the content stays, the file leaves the lists.
pub async fn trash(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
) -> Response {
    let mut scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let file = match find(&scope, &id, FileStatus::Active) {
        Ok(file) => file.clone(),
        Err(response) => return response,
    };
    let account = scope.account.clone();
    match state.app.with_account_lock(&account, || {
        scope.store.append_batch(vec![retired(&file, "trashed")])
    }) {
        Some(Ok(_)) => Json(json!({ "ok": true, "id": id })).into_response(),
        _ => unavailable(),
    }
}

/// `POST spaces/{space}/files/{file}/restore`: the undo of a trash.
pub async fn restore(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path((space, id)): Path<(String, String)>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let file = match find(&scope, &id, FileStatus::Retired) {
        Ok(file) => file.clone(),
        Err(response) => return response,
    };
    if taken(&scope, &file.space, &file.name, &file.id) {
        return failure(
            StatusCode::CONFLICT,
            "name_taken",
            "A file with that name exists in this folder.",
        );
    }
    let event = stored(&file, &file.space, &file.name);
    commit(&state, scope, vec![event], &space, &id, &identity)
}

/// `GET spaces/{space}/code`: whether the folder is linked to a repository, and its map.
pub async fn code(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(space): Path<String>,
) -> Response {
    let scope = match open(&state, &identity, Some(&space)) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let linked = crate::codemap::linked(&state.app, &scope.account, &space);
    let data = crate::codemap::data_of(&state.app);
    let copy = linked
        .as_deref()
        .zip(data.as_deref())
        .and_then(|(name, data)| crate::codemap::read(data, &scope.account, name));
    match copy {
        Some(copy) => {
            let files: Vec<Value> = copy
                .files
                .iter()
                .map(|(path, text)| json!([path, text.lines().count()]))
                .collect();
            Json(json!({
                "linked": true,
                "name": copy.name,
                "revision": copy.revision,
                "date": copy.date,
                "files": files,
                "skipped": { "secret": copy.skipped.secret, "large": copy.skipped.large, "unreadable": copy.skipped.unreadable },
            }))
            .into_response()
        }
        None => Json(json!({ "linked": false })).into_response(),
    }
}

/// `GET files`: every file of the account. Only the global page calls it.
pub async fn all_files(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Query(query): Query<FilesQuery>,
) -> Response {
    let scope = match open(&state, &identity, None) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    let words = words_of(query.q.as_deref().unwrap_or(""));
    let mut files: Vec<&FileRecord> = scope
        .state
        .files
        .values()
        .filter(|file| {
            file.account == scope.account
                && file.status == FileStatus::Active
                && scope.tree.contains(&file.space)
        })
        .filter(|file| {
            words.is_empty()
                || matches(&fold(&file.name), &words)
                || matches(&fold(&scope.path(&file.space).join(" ")), &words)
        })
        .collect();
    // Grouped by folder path, then by name.
    let mut keyed: Vec<(String, &FileRecord)> = files
        .drain(..)
        .map(|file| (fold(&scope.path(&file.space).join("/")), file))
        .collect();
    keyed.sort_by_cached_key(|(path, file)| (path.clone(), fold(&file.name)));
    let total = keyed.len();
    let offset = query.offset.unwrap_or(0).min(total);
    let limit = query.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    Json(json!({
        "files": keyed.iter().skip(offset).take(limit).map(|(_, file)| info(&scope, file)).collect::<Vec<_>>(),
        "total": total,
        "offset": offset,
    }))
    .into_response()
}

/// `GET files/{file}/content`
pub async fn all_content(
    AxumState(state): AxumState<BotsState>,
    Extension(identity): Extension<Identity>,
    Path(id): Path<String>,
    Query(query): Query<ContentQuery>,
) -> Response {
    let scope = match open(&state, &identity, None) {
        Ok(scope) => scope,
        Err(response) => return response,
    };
    match find(&scope, &id, FileStatus::Active) {
        Ok(file) => bytes_of(&state, &scope, file, query.download.is_some()),
        Err(response) => response,
    }
}
