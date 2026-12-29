// SPDX-License-Identifier: AGPL-3.0-only
//! The memory web interface lives under `/mem`.
//!
//! The pages that used to be served at the root of the site (`/app`, `/account`,
//! `/aide`, ...) are served under [`PREFIX`]; `/` belongs to the bots workspace
//! when the bots module is on, and redirects to `/mem` otherwise.
//!
//! Compatibility rules:
//!
//! - A GET or HEAD request to a page path that moved gets a permanent redirect
//!   to the same path under `/mem`, query string included ([`redirect_old_pages`]).
//! - Everything that is not a page keeps its path: the assistant and
//!   authorization endpoints (`/mcp`, `/token`, `/register`, `/revoke`,
//!   `/authorize`, `/.well-known/...`), `/healthz`, the voice and transcription
//!   API, sign-in provider callbacks, static assets, and every form post and
//!   script call that an old page issues.
//! - [`ratelimit`](crate::ratelimit) and the navigation use [`logical_path`] so
//!   that a page under `/mem` is treated like the page it replaces.

use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;

use crate::App;

/// Colour tokens and navigation pieces shared by the memory pages and the bots
/// workspace (served to the latter as `/shell.css`).
pub const SHELL_TOKENS: &str = include_str!("../assets/shell/shell.css");

/// Where the memory interface is served.
pub const PREFIX: &str = "/mem";

/// Page paths that moved, matched exactly.
const MOVED_EXACT: &[&str] = &[
    "/aide",
    "/account",
    "/account/2fa",
    "/account/devices",
    "/admin",
    "/app",
    "/brancher",
    "/connexions",
    "/import",
    "/janitor",
    "/join",
    "/journal",
    "/login/key",
    "/login/recovery",
    "/providers",
    "/regles",
    "/set-password",
    "/settings",
    "/setup",
    "/storage",
    "/storage/recovery",
    "/unlock",
    "/users",
    "/voice",
];

/// Page paths that moved with everything below them.
const MOVED_BELOW: &[&str] = &["/app/", "/apps/", "/brancher/"];

/// True when `path` is a page of the memory interface at its previous address.
pub fn moved(path: &str) -> bool {
    MOVED_EXACT.contains(&path) || MOVED_BELOW.iter().any(|prefix| path.starts_with(prefix))
}

/// The path without the `/mem` prefix, so that code written for the previous
/// addresses (navigation highlighting, rate limits) sees the page it knows.
pub fn logical_path(path: &str) -> &str {
    match path.strip_prefix(PREFIX) {
        Some("") => "/",
        Some(rest) if rest.starts_with('/') => rest,
        _ => path,
    }
}

/// Where a request for a page at its previous address goes, when it moved.
pub fn new_location(path: &str, query: Option<&str>) -> Option<String> {
    if !moved(path) {
        return None;
    }
    Some(match query {
        Some(query) => format!("{PREFIX}{path}?{query}"),
        None => format!("{PREFIX}{path}"),
    })
}

/// A page address (path and optional query) as it is served now: under `/mem`
/// when the page moved, unchanged otherwise.
pub fn memory_path(path_and_query: impl AsRef<str>) -> String {
    let path_and_query = path_and_query.as_ref();
    let (path, query) = match path_and_query.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path_and_query, None),
    };
    new_location(path, query).unwrap_or_else(|| path_and_query.to_string())
}

/// Permanent redirect of a page at its previous address, for GET and HEAD.
/// Other methods go through: a form rendered by an old page keeps working.
pub async fn redirect_old_pages(request: Request, next: Next) -> Response {
    if matches!(*request.method(), Method::GET | Method::HEAD) {
        if let Some(target) = new_location(request.uri().path(), request.uri().query()) {
            return Redirect::permanent(&target).into_response();
        }
    }
    next.run(request).await
}

/// Request extension set when the bots workspace is on: the navigation of the
/// memory interface then offers a link back to it.
#[derive(Clone, Copy)]
pub struct HomeLink;

/// True when the page is shown inside the workspace (an iframe of the same
/// site, or `?embed=1`): it then leaves out its own top bar and navigation.
/// Browsers keep `Sec-Fetch-Dest: iframe` through links, forms and redirects.
pub fn is_embedded(request: &Request) -> bool {
    request.headers().get("sec-fetch-dest").and_then(|value| value.to_str().ok()) == Some("iframe")
        || request.uri().query().is_some_and(|query| query.split('&').any(|pair| pair == "embed=1"))
}

/// Point the links of generated navigation at [`PREFIX`], and add the link to
/// the workspace when it is on. Only page links are touched.
pub fn decorate_nav(html: &str, home: Option<&str>) -> String {
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    while let Some(start) = ["href=\"", "action=\""]
        .iter()
        .filter_map(|marker| rest.find(marker).map(|at| (at, marker.len())))
        .min()
    {
        let (at, marker_len) = start;
        let value_start = at + marker_len;
        out.push_str(&rest[..value_start]);
        rest = &rest[value_start..];
        let end = rest.find('"').unwrap_or(rest.len());
        let value = &rest[..end];
        let path = value.split(['?', '#']).next().unwrap_or("");
        if value.starts_with('/') && moved(path) {
            out.push_str(PREFIX);
        }
        out.push_str(value);
        rest = &rest[end..];
    }
    out.push_str(rest);
    match home {
        Some(link) => match out.find("<nav class=\"tabs\"") {
            Some(at) => {
                out.insert_str(at, link);
                out
            }
            None => out,
        },
        None => out,
    }
}

/// Home page of an instance where the bots workspace is not on.
pub fn root_redirect() -> Router<App> {
    Router::new().route("/", get(root_to_memory))
}

async fn root_to_memory(request: Request) -> Response {
    let target = match request.uri().query() {
        Some(query) => format!("{PREFIX}?{query}"),
        None => PREFIX.to_string(),
    };
    match header::HeaderValue::from_str(&target) {
        Ok(location) => (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, location)]).into_response(),
        Err(_) => Redirect::temporary(PREFIX).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_path_strips_only_the_prefix() {
        assert_eq!(logical_path("/mem"), "/");
        assert_eq!(logical_path("/mem/app/search"), "/app/search");
        assert_eq!(logical_path("/memory"), "/memory");
        assert_eq!(logical_path("/app"), "/app");
    }

    #[test]
    fn navigation_links_follow_the_pages() {
        let html = r##"<a href="/app">A</a><a href="/app/search?q=1">B</a><form action="/app/search"></form>
<a href="/mem/app">C</a><a href="#x">D</a><form method="post" action="/logout"></form><a href="/">E</a>"##;
        let out = decorate_nav(html, None);
        assert!(out.contains(r#"href="/mem/app">A"#));
        assert!(out.contains(r#"href="/mem/app/search?q=1""#));
        assert!(out.contains(r#"action="/mem/app/search""#));
        assert!(out.contains(r#"href="/mem/app">C"#), "already prefixed: {out}");
        assert!(out.contains(r##"href="#x""##));
        assert!(out.contains(r#"action="/logout""#));
        assert!(out.contains(r#"href="/">E"#));
        let nav = r#"<nav class="tabs" aria-label="m"><a href="/app">M</a></nav>"#;
        let with_home = decorate_nav(nav, Some(r#"<nav class="switch"></nav>"#));
        assert!(with_home.starts_with(r#"<nav class="switch"></nav><nav class="tabs" aria-label="m"><a href="/mem/app">"#), "{with_home}");
    }

    #[test]
    fn memory_path_prefixes_pages_only() {
        assert_eq!(memory_path("/app/search?q=a"), "/mem/app/search?q=a");
        assert_eq!(memory_path("/journal"), "/mem/journal");
        assert_eq!(memory_path("/mem/app"), "/mem/app");
        assert_eq!(memory_path("/mcp"), "/mcp");
        assert_eq!(memory_path("/?next=%2Fapp"), "/?next=%2Fapp");
    }

    #[test]
    fn machine_paths_are_never_moved() {
        for path in [
            "/", "/mcp", "/mcp/info", "/token", "/register", "/revoke", "/authorize", "/authorize/consent",
            "/healthz", "/.well-known/oauth-authorization-server", "/login", "/logout", "/onboarding",
            "/auth/loculus/start", "/voice/upload/start", "/voice/tasks", "/v1/models", "/logo.svg",
            "/dash/vendor/chart.js", "/api/bots/v1/tree", "/mem", "/mem/app", "/application",
        ] {
            assert!(!moved(path), "{path}");
        }
    }
}
