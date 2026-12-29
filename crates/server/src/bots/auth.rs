// SPDX-License-Identifier: AGPL-3.0-only
//! Authentication of the bots workspace: one small interface, two modes.
//!
//! - [`SessionAuth`]: the account session of the web interface (cookie), with
//!   the same double-submit CSRF token as the rest of the site. This is the
//!   default and the only mode of a hosted instance.
//! - [`LocalTokenAuth`]: a single-user install on one device. A secret token
//!   (bearer header, or WebSocket subprotocol) stands for one account. It is
//!   off unless asked for, needs an explicit token, and refuses to run on
//!   anything but a loopback address (see [`Runtime::check_bind`]).
//!
//! Both modes share [`authorize`], which every bots route and every upgrade to
//! a WebSocket goes through. Anonymous requests and requests that a browser
//! marks as coming from another origin are refused before any data is read.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::http::{header, HeaderMap, Method};

use crate::App;

use super::BotsConfig;

/// Environment variable that picks the mode: `session` (default) or `local`.
pub const ENV_AUTH: &str = "ARCULA_BOTS_AUTH";
/// Secret of the local mode. Required there, at least [`MIN_TOKEN_LEN`] characters.
pub const ENV_LOCAL_TOKEN: &str = "ARCULA_BOTS_LOCAL_TOKEN";
/// Account the local token stands for. Optional when the instance has one account.
pub const ENV_LOCAL_ACCOUNT: &str = "ARCULA_BOTS_LOCAL_ACCOUNT";

pub const MIN_TOKEN_LEN: usize = 24;

/// Who a request is made by, once the credentials were accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub account: String,
    pub mode: &'static str,
}

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No valid credential.
    Unauthenticated,
    /// The browser says the request comes from another origin, or no origin was given where one is required.
    ForeignOrigin,
    /// An unsafe method without the matching CSRF token.
    Csrf,
    /// Local mode, and the request did not arrive on the loopback interface.
    NotLocal,
}

/// What a request is about to do, from the point of view of origin checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Read,
    Write,
    Upgrade,
}

impl Intent {
    pub fn of(method: &Method, headers: &HeaderMap) -> Self {
        let upgrade = headers
            .get(header::UPGRADE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
        if upgrade {
            Intent::Upgrade
        } else if matches!(*method, Method::GET | Method::HEAD) {
            Intent::Read
        } else {
            Intent::Write
        }
    }
}

/// A way of telling who is calling.
pub trait Authenticator: Send + Sync {
    /// Name of the mode, sent to the client (`session` or `token`).
    fn mode(&self) -> &'static str;

    /// Where a person signs in, when the mode has a sign-in page.
    fn login_url(&self) -> Option<&'static str>;

    /// True when the credential travels by itself with every browser request
    /// (a cookie). Such a credential needs the origin and CSRF checks.
    fn ambient(&self) -> bool;

    /// Admission before any credential is looked at.
    fn admit(&self, _peer: Option<SocketAddr>, _headers: &HeaderMap) -> Result<(), Refusal> {
        Ok(())
    }

    /// The account behind the credentials of the request, if they are valid.
    fn identify(&self, app: &App, headers: &HeaderMap) -> Option<Identity>;
}

/// Account session of the web interface.
pub struct SessionAuth;

impl Authenticator for SessionAuth {
    fn mode(&self) -> &'static str {
        "session"
    }

    fn login_url(&self) -> Option<&'static str> {
        Some("/mem?next=%2F")
    }

    fn ambient(&self) -> bool {
        true
    }

    fn identify(&self, app: &App, headers: &HeaderMap) -> Option<Identity> {
        let account = crate::site::current_account(app, headers)?;
        Some(Identity { account, mode: self.mode() })
    }
}

/// Single secret for a single-user install on one device.
pub struct LocalTokenAuth {
    token: String,
    account: Option<String>,
}

impl LocalTokenAuth {
    pub fn new(token: String, account: Option<String>) -> Result<Self, String> {
        if token.trim().len() < MIN_TOKEN_LEN || token.trim() != token {
            return Err(format!(
                "{ENV_LOCAL_TOKEN} must be at least {MIN_TOKEN_LEN} characters, without surrounding spaces"
            ));
        }
        Ok(LocalTokenAuth { token, account })
    }

    fn account_for(&self, app: &App) -> Option<String> {
        let accounts = app.store.read().accounts().ok()?;
        match &self.account {
            Some(wanted) => accounts.into_iter().find(|account| account == wanted),
            None if accounts.len() == 1 => accounts.into_iter().next(),
            None => None,
        }
    }
}

impl Authenticator for LocalTokenAuth {
    fn mode(&self) -> &'static str {
        "token"
    }

    fn login_url(&self) -> Option<&'static str> {
        None
    }

    fn ambient(&self) -> bool {
        false
    }

    fn admit(&self, peer: Option<SocketAddr>, headers: &HeaderMap) -> Result<(), Refusal> {
        // Only a peer that is known to be on this device, with no proxy in between.
        if !peer.is_some_and(|peer| is_loopback(peer.ip())) {
            return Err(Refusal::NotLocal);
        }
        for forwarded in ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-real-ip", "cf-connecting-ip"] {
            if headers.contains_key(forwarded) {
                return Err(Refusal::NotLocal);
            }
        }
        // A name that resolves to this device from a page of another site (DNS rebinding) is not ours.
        let host = headers.get(header::HOST).and_then(|value| value.to_str().ok()).unwrap_or("");
        if !is_loopback_host(host) {
            return Err(Refusal::NotLocal);
        }
        Ok(())
    }

    fn identify(&self, app: &App, headers: &HeaderMap) -> Option<Identity> {
        let offered = bearer_token(headers)?;
        if !constant_time_eq(offered.as_bytes(), self.token.as_bytes()) {
            return None;
        }
        let account = self.account_for(app)?;
        Some(Identity { account, mode: self.mode() })
    }
}

/// Settings and authenticator of the module, as the router uses them.
#[derive(Clone)]
pub struct Runtime {
    pub config: BotsConfig,
    pub auth: Arc<dyn Authenticator>,
    local: bool,
    /// Provider that answers instead of the demo provider (tests and embedders).
    /// It is registered under the name `demo`, which is what a space uses by default.
    chat_provider: Option<Arc<dyn super::provider::Provider>>,
    /// Provider home and workspace root; read from the environment when absent.
    providers: Option<super::provider_config::ProvidersConfig>,
}

impl Runtime {
    /// Module on, with the given authenticator.
    pub fn new(auth: Arc<dyn Authenticator>) -> Self {
        let local = auth.mode() == "token";
        Runtime { config: BotsConfig { enabled: true, ..BotsConfig::default() }, auth, local, chat_provider: None, providers: None }
    }

    /// Module on, account session mode.
    pub fn session() -> Self {
        Runtime::new(Arc::new(SessionAuth))
    }

    /// Module on, local single-user mode.
    pub fn local(token: &str, account: Option<&str>) -> Result<Self, String> {
        let auth = LocalTokenAuth::new(token.to_string(), account.map(str::to_string))?;
        Ok(Runtime::new(Arc::new(auth)))
    }

    /// Answer with this provider instead of the demo provider. Its name must be `demo`.
    pub fn with_chat_provider(mut self, provider: Arc<dyn super::provider::Provider>) -> Self {
        self.chat_provider = Some(provider);
        self
    }

    /// Use this provider configuration instead of the environment (tests and embedders).
    pub fn with_providers_config(mut self, config: super::provider_config::ProvidersConfig) -> Self {
        self.providers = Some(config);
        self
    }

    pub(super) fn providers_config(&self) -> super::provider_config::ProvidersConfig {
        self.providers.clone().unwrap_or_else(super::provider_config::ProvidersConfig::from_env)
    }

    pub(super) fn chat_provider(&self) -> Option<Arc<dyn super::provider::Provider>> {
        self.chat_provider.clone()
    }

    /// Module off: `/` goes to the memory interface and no bots route exists.
    pub fn disabled() -> Self {
        Runtime { config: BotsConfig::default(), auth: Arc::new(SessionAuth), local: false, chat_provider: None, providers: None }
    }

    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let config = BotsConfig::from_lookup(&lookup);
        if !config.enabled {
            return Ok(Runtime::disabled());
        }
        let mode = lookup(ENV_AUTH).unwrap_or_default().trim().to_ascii_lowercase();
        let built = match mode.as_str() {
            "" | "session" => Ok(Runtime::session()),
            "local" => {
                let token = lookup(ENV_LOCAL_TOKEN)
                    .ok_or_else(|| format!("{ENV_AUTH}=local needs {ENV_LOCAL_TOKEN}"))?;
                let account = lookup(ENV_LOCAL_ACCOUNT).filter(|value| !value.trim().is_empty());
                Runtime::local(&token, account.as_deref())
            }
            other => Err(format!("{ENV_AUTH} must be `session` or `local`, not `{other}`")),
        };
        // The settings read from the environment (default provider, general folder) apply to every mode.
        built.map(|runtime| Runtime { config, ..runtime })
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// Whether this is the local single-user mode.
    pub fn is_local(&self) -> bool {
        self.local
    }

    /// Startup check of the addresses the server listens on. The local mode
    /// accepts loopback addresses only, and never a public instance.
    pub fn check_bind(&self, addresses: &[String], public: bool) -> Result<(), String> {
        if !self.enabled() || !self.local {
            return Ok(());
        }
        if public {
            return Err(format!("{ENV_AUTH}=local cannot be used on a public instance"));
        }
        for address in addresses {
            let host = host_of(address);
            let loopback = host == "localhost" || host.parse::<IpAddr>().is_ok_and(is_loopback);
            if !loopback {
                return Err(format!(
                    "{ENV_AUTH}=local only listens on loopback addresses, `{address}` is not one"
                ));
            }
        }
        Ok(())
    }
}

/// Every bots route and upgrade calls this first.
pub fn authorize(
    runtime: &Runtime,
    app: &App,
    peer: Option<SocketAddr>,
    method: &Method,
    headers: &HeaderMap,
) -> Result<Identity, Refusal> {
    let auth = runtime.auth.as_ref();
    auth.admit(peer, headers)?;
    let intent = Intent::of(method, headers);
    if !origin_allowed(headers, intent, auth.ambient()) {
        return Err(Refusal::ForeignOrigin);
    }
    let identity = auth.identify(app, headers).ok_or(Refusal::Unauthenticated)?;
    if auth.ambient() && intent == Intent::Write {
        let offered = headers.get("x-csrf-token").and_then(|value| value.to_str().ok()).unwrap_or("");
        if !crate::site::csrf_ok(headers, offered) {
            return Err(Refusal::Csrf);
        }
    }
    Ok(identity)
}

/// Origin policy. A browser always says where a WebSocket upgrade or a cross-site
/// request comes from; a request with neither header is a script or a tool.
///
/// - `Sec-Fetch-Site` other than `same-origin` or `none`: refused.
/// - `Origin` present: its host must be the host the request was sent to
///   (or the first forwarded host, or an address of `ARCULA_PUBLIC_URL`).
/// - A credential that travels by itself (cookie) needs `Origin` on an upgrade,
///   and `Origin` or `Sec-Fetch-Site: same-origin` on an unsafe method.
pub fn origin_allowed(headers: &HeaderMap, intent: Intent, ambient: bool) -> bool {
    let value = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let fetch_site = value("sec-fetch-site");
    if fetch_site.is_some_and(|site| site != "same-origin" && site != "none") {
        return false;
    }
    match value(header::ORIGIN.as_str()) {
        Some(origin) => same_host(origin, headers),
        None => match intent {
            Intent::Upgrade => !ambient,
            Intent::Write => !ambient || fetch_site == Some("same-origin"),
            Intent::Read => true,
        },
    }
}

fn same_host(origin: &str, headers: &HeaderMap) -> bool {
    let Some((_, authority)) = origin.split_once("://") else { return false };
    if authority.is_empty() || authority.contains('/') || authority.contains('@') {
        return false;
    }
    let value = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let matches = |host: &str| host.trim().eq_ignore_ascii_case(authority);
    if value("host").is_some_and(matches) {
        return true;
    }
    if value("x-forwarded-host").and_then(|list| list.split(',').next()).is_some_and(matches) {
        return true;
    }
    if let Ok(list) = std::env::var("ARCULA_PUBLIC_URL") {
        return list
            .split(',')
            .map(|base| base.trim().trim_end_matches('/'))
            .any(|base| base.eq_ignore_ascii_case(origin.trim_end_matches('/')));
    }
    false
}

/// Token from `Authorization: Bearer` or from the `bearer.<token>` WebSocket subprotocol.
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    if let Some(value) = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()) {
        let (scheme, rest) = value.split_once(' ')?;
        if scheme.eq_ignore_ascii_case("bearer") && !rest.trim().is_empty() {
            return Some(rest.trim().to_string());
        }
        return None;
    }
    headers
        .get_all("sec-websocket-protocol")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .find_map(|item| item.trim().strip_prefix("bearer.").map(str::to_string))
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut difference = left.len() ^ right.len();
    for index in 0..left.len().max(right.len()) {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        difference |= usize::from(a ^ b);
    }
    difference == 0
}

fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|mapped| mapped.is_loopback()),
    }
}

/// `host`, `host:port`, `[v6]` or `[v6]:port`, without the port.
fn host_of(authority: &str) -> String {
    let authority = authority.trim();
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("").to_string();
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && port.chars().all(|c| c.is_ascii_digit()) => host.to_string(),
        _ => authority.to_string(),
    }
}

fn is_loopback_host(authority: &str) -> bool {
    let host = host_of(authority);
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(is_loopback)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        map
    }

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string())
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn same_origin_is_accepted_and_foreign_origin_refused() {
        let own = headers(&[("host", "scribe.test"), ("origin", "https://scribe.test")]);
        assert!(origin_allowed(&own, Intent::Upgrade, true));
        assert!(origin_allowed(&own, Intent::Write, true));
        let foreign = headers(&[("host", "scribe.test"), ("origin", "https://evil.test")]);
        for intent in [Intent::Read, Intent::Write, Intent::Upgrade] {
            assert!(!origin_allowed(&foreign, intent, true));
            assert!(!origin_allowed(&foreign, intent, false));
        }
        for odd in ["null", "https://scribe.test.evil.test", "https://scribe.test@evil.test", "scribe.test"] {
            let tricky = headers(&[("host", "scribe.test"), ("origin", odd)]);
            assert!(!origin_allowed(&tricky, Intent::Read, true), "{odd}");
        }
    }

    #[test]
    fn a_cookie_needs_an_origin_on_upgrades_and_writes() {
        let bare = headers(&[("host", "scribe.test")]);
        assert!(origin_allowed(&bare, Intent::Read, true));
        assert!(!origin_allowed(&bare, Intent::Upgrade, true));
        assert!(!origin_allowed(&bare, Intent::Write, true));
        assert!(origin_allowed(&bare, Intent::Upgrade, false), "a bearer client is not a browser");
        let fetch = headers(&[("host", "scribe.test"), ("sec-fetch-site", "same-origin")]);
        assert!(origin_allowed(&fetch, Intent::Write, true));
        let cross = headers(&[("host", "scribe.test"), ("sec-fetch-site", "cross-site")]);
        assert!(!origin_allowed(&cross, Intent::Read, false));
        let sibling = headers(&[("host", "scribe.test"), ("sec-fetch-site", "same-site")]);
        assert!(!origin_allowed(&sibling, Intent::Read, true));
    }

    #[test]
    fn intent_follows_the_method_and_the_upgrade_header() {
        let none = HeaderMap::new();
        assert_eq!(Intent::of(&Method::GET, &none), Intent::Read);
        assert_eq!(Intent::of(&Method::POST, &none), Intent::Write);
        assert_eq!(Intent::of(&Method::PATCH, &none), Intent::Write);
        assert_eq!(Intent::of(&Method::GET, &headers(&[("upgrade", "WebSocket")])), Intent::Upgrade);
    }

    #[test]
    fn the_token_travels_as_a_bearer_header_or_a_subprotocol() {
        assert_eq!(bearer_token(&headers(&[("authorization", "Bearer abc")])).as_deref(), Some("abc"));
        assert_eq!(bearer_token(&headers(&[("authorization", "bearer abc")])).as_deref(), Some("abc"));
        assert_eq!(bearer_token(&headers(&[("authorization", "Basic abc")])), None);
        assert_eq!(
            bearer_token(&headers(&[("sec-websocket-protocol", "scribe.v1, bearer.abc")])).as_deref(),
            Some("abc")
        );
        assert_eq!(bearer_token(&headers(&[("sec-websocket-protocol", "scribe.v1")])), None);
        assert_eq!(bearer_token(&HeaderMap::new()), None);
    }

    #[test]
    fn constant_time_comparison_is_exact() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(!constant_time_eq(b"", b"a"));
    }

    #[test]
    fn local_mode_admits_loopback_only() {
        let auth = LocalTokenAuth::new(TOKEN.into(), None).unwrap();
        let local: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let v6: SocketAddr = "[::1]:5000".parse().unwrap();
        let lan: SocketAddr = "203.0.113.5:5000".parse().unwrap();
        let ok = headers(&[("host", "127.0.0.1:8791")]);
        assert_eq!(auth.admit(Some(local), &ok), Ok(()));
        assert_eq!(auth.admit(Some(v6), &headers(&[("host", "[::1]:8791")])), Ok(()));
        assert_eq!(auth.admit(Some(local), &headers(&[("host", "localhost:8791")])), Ok(()));
        assert_eq!(auth.admit(Some(lan), &ok), Err(Refusal::NotLocal));
        assert_eq!(auth.admit(None, &ok), Err(Refusal::NotLocal));
        assert_eq!(auth.admit(Some(local), &headers(&[("host", "rebind.test")])), Err(Refusal::NotLocal));
        assert_eq!(
            auth.admit(Some(local), &headers(&[("host", "localhost"), ("x-forwarded-for", "203.0.113.9")])),
            Err(Refusal::NotLocal)
        );
    }

    #[test]
    fn local_mode_needs_a_long_token_and_refuses_other_binds() {
        assert!(LocalTokenAuth::new("short".into(), None).is_err());
        assert!(LocalTokenAuth::new(format!(" {TOKEN}"), None).is_err());
        let runtime = Runtime::local(TOKEN, None).unwrap();
        let bind = |list: &[&str], public| {
            runtime.check_bind(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>(), public)
        };
        assert!(bind(&["127.0.0.1:8791"], false).is_ok());
        assert!(bind(&["[::1]:8791", "localhost:9000"], false).is_ok());
        assert!(bind(&["0.0.0.0:8791"], false).is_err());
        assert!(bind(&["127.0.0.1:8791", "203.0.113.9:8791"], false).is_err());
        assert!(bind(&["example.test:8791"], false).is_err());
        assert!(bind(&["127.0.0.1:8791"], true).is_err());
        // The session mode has no such restriction.
        assert!(Runtime::session().check_bind(&["0.0.0.0:8791".to_string()], true).is_ok());
    }

    #[test]
    fn the_mode_is_chosen_by_the_environment_and_off_by_default() {
        assert!(!Runtime::from_lookup(env(&[])).unwrap().enabled());
        assert!(!Runtime::from_lookup(env(&[("ARCULA_BOTS_AUTH", "local")])).unwrap().enabled());
        let session = Runtime::from_lookup(env(&[("ARCULA_BOTS", "1")])).unwrap();
        assert!(session.enabled() && !session.is_local());
        assert_eq!(session.auth.mode(), "session");
        let local = Runtime::from_lookup(env(&[
            ("ARCULA_BOTS", "1"),
            ("ARCULA_BOTS_AUTH", "local"),
            ("ARCULA_BOTS_LOCAL_TOKEN", TOKEN),
        ]))
        .unwrap();
        assert!(local.is_local());
        assert_eq!(local.auth.mode(), "token");
        let no_token = Runtime::from_lookup(env(&[("ARCULA_BOTS", "1"), ("ARCULA_BOTS_AUTH", "local")]));
        assert!(no_token.is_err());
        let unknown = Runtime::from_lookup(env(&[("ARCULA_BOTS", "1"), ("ARCULA_BOTS_AUTH", "oidc")]));
        assert!(unknown.is_err());
    }

    #[test]
    fn the_default_provider_and_the_general_folder_come_from_the_environment_in_every_mode() {
        let session = Runtime::from_lookup(env(&[
            ("ARCULA_BOTS", "1"),
            ("ARCULA_BOTS_GENERAL_SPACE", "central"),
            ("ARCULA_BOTS_DEFAULT_PROVIDER", "other"),
        ]))
        .unwrap();
        let local = Runtime::from_lookup(env(&[
            ("ARCULA_BOTS", "1"),
            ("ARCULA_BOTS_AUTH", "local"),
            ("ARCULA_BOTS_LOCAL_TOKEN", TOKEN),
            ("ARCULA_BOTS_GENERAL_SPACE", "central"),
            ("ARCULA_BOTS_DEFAULT_PROVIDER", "other"),
        ]))
        .unwrap();
        for runtime in [session, local] {
            assert_eq!((runtime.config.general_space.as_str(), runtime.config.default_provider.as_str()), ("central", "other"));
        }
    }
}
