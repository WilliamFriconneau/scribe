// SPDX-License-Identifier: AGPL-3.0-only
//! Routes of the bots workspace: the home page and its static files at the
//! root of the site, and the versioned API under `/api/bots/v1/`.
//!
//! The router is only built when the module is on. When it is off, `/`
//! redirects to the memory interface and none of these paths exists.

use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get, post, put};
use axum::{Json, Router};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};

use super::api;
use super::approval_routes as approvals;
use super::binding_routes as bindings;
use super::laws_routes as laws;
use super::chat::{self, ChatHub};
use super::harness::HarnessRuntime;
use super::provider_config::ProvidersRuntime;
use super::provider_routes as providers;
use super::roles_routes as roles;
use super::space_routes as spaces;
use super::ticket_routes as tickets;
use super::todo_source_routes as todo_source;
use super::auth::{authorize, Refusal, Runtime};
use crate::App;

/// Base path of the API. The front-end resolves `api/bots/v1/` against the page.
pub const API_BASE: &str = "/api/bots/v1";

/// State shared by the bots handlers.
#[derive(Clone)]
pub struct BotsState {
    pub app: App,
    pub runtime: Arc<Runtime>,
    pub chat: Arc<ChatHub>,
    pub providers: Arc<ProvidersRuntime>,
    pub harness: Arc<HarnessRuntime>,
}

/// Marks the responses that carry the workspace shell, so that the security
/// headers allow its own scripts and manifest (and nothing else).
#[derive(Clone, Copy)]
pub struct Shell;

/// Content-Security-Policy of the workspace: same-origin files only, no inline script.
pub const SHELL_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data:; font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; \
    form-action 'none'; base-uri 'none'; frame-ancestors 'none'; frame-src 'self'; object-src 'none'";

struct Asset {
    path: &'static str,
    kind: &'static str,
    bytes: &'static [u8],
}

macro_rules! asset {
    ($path:literal, $kind:expr) => {
        Asset { path: $path, kind: $kind, bytes: include_bytes!(concat!("../../assets/bots/", $path)) }
    };
}

const JS: &str = "text/javascript; charset=utf-8";
const PNG: &str = "image/png";

/// Every file of `assets/bots/` except `dev/` (mock API and test pages).
/// A test checks that none is missing.
const ASSETS: &[Asset] = &[
    asset!("index.html", "text/html; charset=utf-8"),
    asset!("app.css", "text/css; charset=utf-8"),
    Asset { path: "shell.css", kind: "text/css; charset=utf-8", bytes: crate::mem::SHELL_TOKENS.as_bytes() },
    asset!("harnesses.html", "text/html; charset=utf-8"),
    asset!("harness.css", "text/css; charset=utf-8"),
    asset!("manifest.webmanifest", "application/manifest+json"),
    asset!("sw.js", JS),
    asset!("icon.svg", "image/svg+xml"),
    asset!("icon-192.png", PNG),
    asset!("icon-512.png", PNG),
    asset!("icon-maskable-512.png", PNG),
    asset!("js/api.js", JS),
    asset!("js/app.js", JS),
    asset!("js/chat.js", JS),
    asset!("js/dom.js", JS),
    asset!("js/laws.js", JS),
    asset!("js/panels.js", JS),
    asset!("js/harness/accounts.js", JS),
    asset!("js/harness/bindings.js", JS),
    asset!("js/harness/client.js", JS),
    asset!("js/harness/errors.js", JS),
    asset!("js/harness/harnesses.js", JS),
    asset!("js/harness/i18n.js", JS),
    asset!("js/harness/install.js", JS),
    asset!("js/harness/main.js", JS),
    asset!("js/harness/ui.js", JS),
    asset!("js/harness/wizard.js", JS),
    asset!("js/terminal.js", JS),
    asset!("js/theme.js", JS),
    asset!("js/transcript.js", JS),
    asset!("js/tree.js", JS),
    asset!("js/widgets.js", JS),
    asset!("vendor/xterm/addon-fit.js", JS),
    asset!("vendor/xterm/xterm.css", "text/css; charset=utf-8"),
];

/// The Scribe 2 interface: every file of `assets/bots/ui/`, embedded by `build.rs` (served under `/ui/`).
mod ui_assets {
    include!(concat!(env!("OUT_DIR"), "/ui_assets.rs"));
}
use ui_assets::UI_FILES;

fn ui_file(path: &str) -> Option<(&'static str, &'static [u8])> {
    UI_FILES.iter().find(|(name, _, _)| *name == path).map(|(_, kind, bytes)| (*kind, *bytes))
}

/// Version of the interface files: changes as soon as one of them changes. It is part of their
/// address (`/ui/v/<version>/...`), so a browser keeps them for good and asks for none again.
fn ui_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        let mut hash = Sha256::new();
        for (path, _, bytes) in UI_FILES {
            hash.update(path.as_bytes());
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
        hash.finalize().iter().take(8).map(|byte| format!("{byte:02x}")).collect()
    })
}

/// `specifier` as written in the module `from`, as a path of `UI_FILES`.
fn resolve_import(from: &str, specifier: &str) -> String {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in specifier.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// Every module that `entry` imports, directly or not (static imports only), without `entry`.
fn module_graph(entry: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut queue = vec![entry.to_string()];
    while let Some(module) = queue.pop() {
        let Some((_, bytes)) = ui_file(&module) else { continue };
        for line in String::from_utf8_lossy(bytes).lines() {
            if !["import ", "export ", "} from "].iter().any(|start| line.starts_with(start)) {
                continue;
            }
            // The specifier is the first quoted text that starts with a dot.
            let Some(specifier) = line.split('"').skip(1).step_by(2).find(|text| text.starts_with('.')) else { continue };
            let target = resolve_import(&module, specifier);
            if target != entry && ui_file(&target).is_some() && found.insert(target.clone()) {
                queue.push(target);
            }
        }
    }
    found
}

/// The page served at `/`: the Scribe 2 frame, pointing at the versioned files and naming every
/// module up front, so that they load side by side instead of one level of imports after another.
fn ui_index() -> &'static [u8] {
    static PAGE: OnceLock<String> = OnceLock::new();
    PAGE.get_or_init(|| {
        let raw = ui_file("ui/index.html").map(|(_, bytes)| String::from_utf8_lossy(bytes)).unwrap_or_default();
        let base = format!("/ui/v/{}/", ui_version());
        let preloads: String = module_graph("ui/js/main.js")
            .iter()
            .filter_map(|path| path.strip_prefix("ui/"))
            .map(|path| format!("  <link rel=\"modulepreload\" href=\"{base}{path}\">\n"))
            .collect();
        raw.replace("\"/ui/", &format!("\"{base}")).replace("</head>", &format!("{preloads}</head>"))
    })
    .as_bytes()
}

/// `GET /ui/v/<version>/<path>`. The current version is kept by the browser; an older one, asked
/// by a page opened before an update, gets today's file and keeps nothing.
async fn versioned_ui(Path((version, path)): Path<(String, String)>) -> Response {
    let path = format!("ui/{path}");
    let Some((kind, bytes)) = ui_file(&path) else { return StatusCode::NOT_FOUND.into_response() };
    #[cfg(debug_assertions)]
    if let Some(response) = ui_from_disk(&path, kind) {
        return response;
    }
    let cache = if version == ui_version() { "public, max-age=31536000, immutable" } else { "no-store" };
    shell_response(kind, bytes, cache)
}

/// Debug builds only: with `SCRIBE_UI_DIR=<path to assets/bots/ui>` the interface files are read from
/// disk on each request, so a front-end change shows on reload without rebuilding.
#[cfg(debug_assertions)]
fn ui_from_disk(path: &str, kind: &'static str) -> Option<Response> {
    let dir = std::env::var_os("SCRIBE_UI_DIR")?;
    let relative = path.strip_prefix("ui/")?;
    if relative.contains("..") {
        return None;
    }
    let bytes = std::fs::read(std::path::Path::new(&dir).join(relative)).ok()?;
    let mut response = Response::new(axum::body::Body::from(bytes));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.extensions_mut().insert(Shell);
    Some(response)
}

/// Paths of the embedded files, relative to `assets/bots/`.
pub fn asset_paths() -> Vec<&'static str> {
    ASSETS.iter().map(|asset| asset.path).chain(UI_FILES.iter().map(|(path, _, _)| *path)).collect()
}

fn shell_response(kind: &'static str, bytes: &'static [u8], cache: &'static str) -> Response {
    let mut response = Response::new(axum::body::Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response.extensions_mut().insert(Shell);
    response
}

/// Build the routes of the module.
pub fn router(app: &App, runtime: Runtime) -> Router<App> {
    if !runtime.enabled() {
        return crate::mem::root_redirect();
    }
    let chat = match runtime.chat_provider() {
        Some(provider) => ChatHub::with_provider(provider),
        None => ChatHub::demo(),
    }
    .with_general(&runtime.config.general_space)
    .with_dispatcher(&std::env::var(super::autonomy::goals::ENV_DISPATCHER).unwrap_or_default());
    let providers_config = runtime.providers_config();
    let harness_runtime = Arc::new(HarnessRuntime::new(providers_config.clone()));
    let provider_runtime = Arc::new(ProvidersRuntime::new(providers_config));
    let state = BotsState { app: app.clone(), runtime: Arc::new(runtime), chat: Arc::new(chat), providers: provider_runtime, harness: harness_runtime };
    // The autonomy loop runs only when the owner switched it on; it needs the runtime of the server.
    if super::autonomy::enabled_in(|name| std::env::var(name).ok()) && tokio::runtime::Handle::try_current().is_ok() {
        let supervisor = super::autonomy::Supervisor::new(
            state.app.clone(),
            state.chat.clone(),
            super::autonomy::Config::standard(&state.app),
            Arc::new(arcula_core::bots::autonomy::SystemClock),
        );
        tokio::spawn(supervisor.run_loop());
    }
    // `/` is the Scribe 2 frame; the previous interface stays reachable at `/legacy`.
    let mut router: Router<BotsState> = Router::new().route("/", get(home)).route("/legacy", get(legacy)).route("/harnesses", get(harnesses_page))
        .route("/ui/v/{version}/{*path}", get(versioned_ui));
    for &(path, kind, bytes) in UI_FILES {
        let serve = move || async move {
            #[cfg(debug_assertions)]
            if let Some(response) = ui_from_disk(path, kind) {
                return response;
            }
            shell_response(kind, bytes, "no-cache")
        };
        router = router.route(&format!("/{path}"), get(serve));
    }
    for asset in ASSETS {
        // The shell and its files hold no data: they are the same for everyone, and the
        // manifest is fetched by the browser without credentials. Every call that returns
        // data goes through the guard below.
        let cache = if asset.path == "index.html" { "no-store" } else { "public, no-cache" };
        let serve = move || async move { shell_response(asset.kind, asset.bytes, cache) };
        // `harnesses.html` is also served at `/harnesses`, which sends a signed-out visitor to sign in.
        router = router.route(&format!("/{}", asset.path), get(serve));
    }
    let api = Router::new()
        .route("/api/bots/v1/session", get(api::session))
        .route("/api/bots/v1/tree", get(api::tree))
        .route("/api/bots/v1/spaces", post(spaces::create))
        .route("/api/bots/v1/spaces/{id}/messages", get(api::messages))
        .route("/api/bots/v1/spaces/{id}/config", get(api::config))
        .route("/api/bots/v1/spaces/{id}/terminal", post(api::terminal))
        .route("/api/bots/v1/spaces/{id}/tickets", get(tickets::list).post(tickets::create))
        .route("/api/bots/v1/spaces/{id}/tickets/{ticket}", get(tickets::get))
        .route("/api/bots/v1/spaces/{id}/tickets/{ticket}/comments", post(tickets::comment))
        .route("/api/bots/v1/spaces/{id}/tickets/{ticket}/transition", post(tickets::transition))
        .route("/api/bots/v1/spaces/{id}/tickets/{ticket}/claim", post(tickets::claim))
        .route("/api/bots/v1/spaces/{id}/tickets/{ticket}/release", post(tickets::release))
        .route("/api/bots/v1/spaces/{id}/todo-source", get(todo_source::read).post(todo_source::write))
        .route("/api/bots/v1/spaces/{id}/laws", get(laws::read))
        .route("/api/bots/v1/spaces/{id}/laws/catalogue", get(laws::catalogue))
        .route("/api/bots/v1/spaces/{id}/laws/items", post(laws::create))
        .route("/api/bots/v1/spaces/{id}/laws/items/{item}", post(laws::update))
        .route("/api/bots/v1/spaces/{id}/laws/items/{item}/retire", post(laws::retire))
        .route("/api/bots/v1/spaces/{id}/laws/order", post(laws::reorder))
        .route("/api/bots/v1/spaces/{id}/laws/links", post(laws::link))
        .route("/api/bots/v1/spaces/{id}/laws/links/{link}/remove", post(laws::unlink))
        .route("/api/bots/v1/spaces/{id}/laws/exceptions", post(laws::except))
        .route("/api/bots/v1/spaces/{id}/laws/exceptions/{exception}/remove", post(laws::unexcept))
        .route("/api/bots/v1/spaces/{id}/laws/import", post(laws::import))
        .route("/api/bots/v1/spaces/{id}/laws/promote", post(laws::promote))
        .route("/api/bots/v1/approvals", get(approvals::list))
        .route("/api/bots/v1/roles", get(roles::library))
        .route("/api/bots/v1/roles/{role}", get(roles::read))
        .route("/api/bots/v1/roles/{role}/skills", post(roles::add_skill))
        .route("/api/bots/v1/spaces/{id}/roles", get(roles::worn).put(roles::wear))
        .route("/api/bots/v1/spaces/{id}/mode", put(roles::set_mode))
        .route("/api/bots/v1/spaces/{id}/tool-ceiling", put(roles::set_ceiling))
        .route("/api/bots/v1/spaces/{id}/chat", get(chat::chat))
        .route("/api/bots/v1/overview", get(bindings::overview))
        .route("/api/bots/v1/spaces/{id}/binding", post(bindings::bind))
        .route("/api/bots/v1/spaces/{id}/binding/clear", post(bindings::clear))
        .route("/api/bots/v1/providers", get(providers::list).post(providers::create))
        .route(
            "/api/bots/v1/providers/{id}",
            get(providers::get).patch(providers::update).delete(providers::delete),
        )
        .route("/api/bots/v1/providers/{id}/test", post(providers::test))
        .route("/api/bots/v1/{*rest}", any(api::unknown));
    // The registry of MCP servers (#265, #270) has its own routes; they sit behind the same guard.
    let api = super::memory_routes::mount(super::autonomy::routes::mount(api));
    let api = super::connections_routes::mount(super::harness::legacy_routes::mount(super::harness::routes::mount(super::mcp::routes::mount(api)))).layer(middleware::from_fn_with_state(state.clone(), guard));
    router.merge(api).with_state(state)
}

/// The Harnesses page: same sign-in rules as the home page, then the page of the harness manager.
async fn harnesses_page(State(state): State<BotsState>, request: Request) -> Response {
    let asset = ASSETS.iter().find(|a| a.path == "harnesses.html").unwrap_or(&ASSETS[0]);
    workspace_page(state, request, asset.kind, asset.bytes, "/harnesses")
}

/// Home page: the Scribe 2 frame.
async fn home(State(state): State<BotsState>, request: Request) -> Response {
    #[cfg(debug_assertions)]
    if let Some(response) = ui_from_disk("ui/index.html", "text/html; charset=utf-8") {
        // Same sign-in rule as the embedded page: let `workspace_page` decide, then swap the body.
        let gate = workspace_page(state, request, "text/html; charset=utf-8", b"", "/");
        return if gate.status() == StatusCode::OK { response } else { gate };
    }
    workspace_page(state, request, "text/html; charset=utf-8", ui_index(), "/")
}

/// The previous workspace shell, kept at `/legacy` until the new interface covers everything.
async fn legacy(State(state): State<BotsState>, request: Request) -> Response {
    workspace_page(state, request, ASSETS[0].kind, ASSETS[0].bytes, "/legacy")
}

/// A workspace page. With the account session, a person who is not
/// signed in is sent to the sign-in page, which comes back here afterwards.
fn workspace_page(state: BotsState, request: Request, kind: &'static str, page: &'static [u8], default_next: &str) -> Response {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0);
    let headers = request.headers();
    let auth = state.runtime.auth.as_ref();
    if let Err(refusal) = auth.admit(peer, headers) {
        return refuse(&state, refusal);
    }
    if auth.ambient() && auth.identify(&state.app, headers).is_none() {
        // Always carry a `next`: the page asked for when it is a valid local path,
        // `/` otherwise. Other parameters (a proxy adds its own on return) are
        // dropped: forwarding them used to lose the way back to the workspace.
        let next = crate::loculus::requested_next(request.uri().query()).unwrap_or_else(|| default_next.to_string());
        return Redirect::to(&format!("/mem?next={}", crate::loculus::encode(&next))).into_response();
    }
    shell_response(kind, page, "no-store")
}

/// Runs before every API route, WebSocket upgrades included.
async fn guard(State(state): State<BotsState>, mut request: Request, next: Next) -> Response {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0);
    match authorize(&state.runtime, &state.app, peer, request.method(), request.headers()) {
        Ok(identity) => {
            request.extensions_mut().insert(identity);
            next.run(request).await
        }
        Err(refusal) => refuse(&state, refusal),
    }
}

/// JSON error in the shape of the API contract.
pub fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": message } }))).into_response()
}

fn refuse(state: &BotsState, refusal: Refusal) -> Response {
    match refusal {
        Refusal::Unauthenticated => {
            let mut auth = json!({ "mode": state.runtime.auth.mode() });
            if let Some(url) = state.runtime.auth.login_url() {
                auth["login_url"] = json!(url);
            }
            let body = json!({ "error": { "code": "unauthenticated", "message": "Sign in required." }, "auth": auth });
            (StatusCode::UNAUTHORIZED, Json(body)).into_response()
        }
        Refusal::ForeignOrigin => error(StatusCode::FORBIDDEN, "forbidden_origin", "This origin is not allowed."),
        Refusal::Csrf => error(StatusCode::FORBIDDEN, "csrf", "The CSRF token is missing or wrong."),
        Refusal::NotLocal => error(StatusCode::FORBIDDEN, "not_local", "This install only answers on this device."),
    }
}
