// SPDX-License-Identifier: AGPL-3.0-only
//! The Connections page as a map: Scribe in the centre, what Scribe connects to on the
//! left (the sources and tools Scribe uses), the clients that use Scribe on the right.
//!
//! The model ([`Model`], [`Node`], [`Status`], [`Edge`]) is plain data built from what the
//! server really knows today: the account's API keys and authorized assistants (clients),
//! the storages and the model providers (sources). Nothing is invented: a planned type
//! (see [`PLANNED`]) is only an entry in the chooser, and becomes a node when its feature
//! exists. Rendering is HTML for the nodes and the panels, plus a small script that draws
//! the edges as inline SVG: no library, no network call.

use crate::assistants::{self, day, window, KINDS};
use crate::i18n::{self, Language};
use crate::site::{date_label, escape, grant_scopes_label, is_owner, key_access_label};
use crate::App;

/// A connection that was not used for this long is idle.
pub(crate) const IDLE_AFTER_SECONDS: i64 = 30 * 24 * 3600;
/// Nodes drawn per side; the rest stays in the list below the map.
pub(crate) const GRAPH_CAP: usize = 8;

const ISSUES: &str = "https://github.com/WilliamFriconneau/scribe/issues";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Side {
    /// What Scribe uses: storages today, later MCP servers, code hosting, agent providers.
    Sources,
    /// What uses Scribe: assistants, applications, API keys.
    Clients,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Status {
    Connected,
    Idle,
    Error,
    Revoked,
    /// Switched off by its owner (an MCP server).
    #[allow(dead_code)]
    Disabled,
}

impl Status {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Status::Connected => "connected",
            Status::Idle => "idle",
            Status::Error => "error",
            Status::Revoked => "revoked",
            Status::Disabled => "disabled",
        }
    }

    fn label(self, language: Language) -> &'static str {
        language.text(match self {
            Status::Connected => i18n::GRAPH_ST_CONNECTED,
            Status::Idle => i18n::GRAPH_ST_IDLE,
            Status::Error => i18n::GRAPH_ST_ERROR,
            Status::Revoked => i18n::GRAPH_ST_REVOKED,
            Status::Disabled => i18n::GRAPH_ST_DISABLED,
        })
    }

    /// A shape that says the same thing as the colour.
    fn mark(self) -> &'static str {
        match self {
            Status::Connected => "●",
            Status::Idle => "○",
            Status::Error => "▲",
            Status::Revoked => "✕",
            Status::Disabled => "⏸",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NodeKind {
    Key,
    Assistant,
    Storage,
    Markdown,
    Provider,
    #[allow(dead_code)]
    Mcp,
}

impl NodeKind {
    fn label(self, language: Language) -> &'static str {
        language.text(match self {
            NodeKind::Key => i18n::GRAPH_KIND_KEY,
            NodeKind::Assistant => i18n::GRAPH_KIND_APP,
            NodeKind::Storage => i18n::GRAPH_KIND_STORAGE,
            NodeKind::Markdown => i18n::GRAPH_KIND_MARKDOWN,
            NodeKind::Provider => i18n::GRAPH_KIND_PROVIDER,
            NodeKind::Mcp => i18n::GRAPH_KIND_MCP,
        })
    }
}

/// One connection of the installation.
#[derive(Clone, Debug)]
pub(crate) struct Node {
    /// Unique on the page; safe in an HTML id.
    pub(crate) id: String,
    pub(crate) side: Side,
    pub(crate) kind: NodeKind,
    /// Raw text; escaped when rendered.
    pub(crate) label: String,
    pub(crate) status: Status,
    /// What the connection may do, already in the page language.
    pub(crate) scope: Option<String>,
    pub(crate) last_use: Option<i64>,
    pub(crate) expires: Option<i64>,
    pub(crate) created: Option<i64>,
    /// An expired key: shown as an error, and its end date is in the past.
    pub(crate) expired: bool,
    /// Other facts for the panel: (name, value), raw text.
    pub(crate) facts: Vec<(String, String)>,
    /// Trusted HTML: the buttons and forms of the panel.
    pub(crate) actions: String,
    /// Trusted HTML: the logo of an assistant.
    pub(crate) logo: String,
}

impl Node {
    pub(crate) fn new(id: String, side: Side, kind: NodeKind, label: String, status: Status) -> Self {
        Node {
            id,
            side,
            kind,
            label,
            status,
            scope: None,
            last_use: None,
            expires: None,
            created: None,
            expired: false,
            facts: Vec::new(),
            actions: String::new(),
            logo: String::new(),
        }
    }
}

/// The link between Scribe and one node: `Scribe -> node` for a source, `node -> Scribe` for a client.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Edge<'a> {
    pub(crate) node: &'a str,
    pub(crate) from_scribe: bool,
    pub(crate) status: Status,
}

#[derive(Debug, Default)]
pub(crate) struct Model {
    pub(crate) nodes: Vec<Node>,
    /// The registry of MCP servers (#265) is available: the chooser offers it, and its nodes exist.
    pub(crate) mcp_enabled: bool,
}

impl Model {
    /// Revoked connections go last on their side, the rest keeps its order.
    pub(crate) fn new(mut nodes: Vec<Node>) -> Self {
        nodes.sort_by_key(|node| node.status == Status::Revoked);
        Model { nodes, mcp_enabled: false }
    }

    pub(crate) fn side(&self, side: Side) -> Vec<&Node> {
        self.nodes.iter().filter(|node| node.side == side).collect()
    }

    /// The nodes drawn on a side and how many are left out.
    pub(crate) fn drawn(&self, side: Side, cap: usize) -> (Vec<&Node>, usize) {
        let all = self.side(side);
        let hidden = all.len().saturating_sub(cap);
        (all.into_iter().take(cap).collect(), hidden)
    }

    pub(crate) fn edges(&self) -> Vec<Edge<'_>> {
        self.nodes
            .iter()
            .map(|node| Edge { node: &node.id, from_scribe: node.side == Side::Sources, status: node.status })
            .collect()
    }
}

/// An API key: revoked, expired (an error: it needs renewing), used lately, or idle.
pub(crate) fn key_status(revoked_at: Option<i64>, expires_at: Option<i64>, last_used_at: Option<i64>, now: i64) -> Status {
    if revoked_at.is_some() {
        Status::Revoked
    } else if expires_at.is_some_and(|end| end <= now) {
        Status::Error
    } else {
        used_status(last_used_at, now)
    }
}

/// An authorized application: used within [`IDLE_AFTER_SECONDS`], or idle.
pub(crate) fn used_status(last_used_at: Option<i64>, now: i64) -> Status {
    match last_used_at {
        Some(at) if now - at <= IDLE_AFTER_SECONDS => Status::Connected,
        _ => Status::Idle,
    }
}

/// A model provider, from the state its last test left (stored in French by the providers page).
pub(crate) fn provider_status(state: &str) -> Status {
    match state {
        "connecté" => Status::Connected,
        "en erreur" => Status::Error,
        _ => Status::Idle,
    }
}

/// A source type that is announced and not built yet.
pub(crate) struct Planned {
    pub(crate) name: i18n::Label,
    pub(crate) ticket: u32,
}

/// Listed as disabled in the sources chooser, never as a node.
pub(crate) const PLANNED: [Planned; 4] = [
    Planned { name: i18n::GRAPH_PLANNED_AGENTS, ticket: 264 },
    Planned { name: i18n::GRAPH_PLANNED_MCP, ticket: 265 },
    Planned { name: i18n::GRAPH_PLANNED_GATEWAY, ticket: 270 },
    Planned { name: i18n::GRAPH_PLANNED_GITHUB, ticket: 268 },
];

/// An identifier that is safe in an HTML id and in a selector.
pub(crate) fn safe_id(prefix: &str, raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    format!("{prefix}-{clean}")
}

fn post_form(action: &str, fields: &[(&str, &str)], button: &str, class: &str, confirm: Option<&str>) -> String {
    let hidden: String = fields
        .iter()
        .map(|(name, value)| format!("<input type=\"hidden\" name=\"{name}\" value=\"{}\">", escape(value)))
        .collect();
    let confirm = confirm.map(|text| format!(" data-confirm=\"{}\"", escape(text))).unwrap_or_default();
    format!(
        "<form method=\"post\" action=\"{action}\">{hidden}<button type=\"submit\" class=\"{class}\"{confirm}>{}</button></form>",
        escape(button)
    )
}

/// Everything the account has connected today. Clients: keys and authorized assistants.
/// Sources: the memory storage, plus (for the owner) the Markdown folder and the model providers.
pub(crate) fn gather(app: &App, account: &str, language: Language) -> Model {
    let now = arcula_core::now();
    let confirm = language.text(i18n::GRAPH_CONFIRM);
    let mut nodes: Vec<Node> = Vec::new();

    let keys = app.store.lock().ok().and_then(|store| store.list_keys(account).ok()).unwrap_or_default();
    for key in &keys {
        let status = key_status(key.revoked_at, key.expires_at, key.last_used_at, now);
        let name = if key.name.is_empty() { language.text(i18n::KEYS_KEY).to_string() } else { key.name.clone() };
        let mut node = Node::new(safe_id("key", &key.key_id), Side::Clients, NodeKind::Key, name, status);
        node.scope = Some(key_access_label(&key.scope, key.spaces.as_deref(), key.workouts, language));
        node.last_use = key.last_used_at;
        node.expires = key.expires_at;
        node.created = Some(key.created_at);
        node.expired = status == Status::Error;
        node.actions = match status {
            Status::Revoked => String::new(),
            Status::Error => post_form("/account/keys/rotate", &[("key_id", &key.key_id)], language.text(i18n::KEYS_RENEW), "secondary", None),
            _ => format!(
                "<button type=\"button\" class=\"secondary\" data-open=\"cle-{id}\" aria-haspopup=\"dialog\">{manage}</button>{renew}{revoke}",
                id = escape(&key.key_id),
                manage = language.text(i18n::KEYS_MANAGE),
                renew = post_form("/account/keys/rotate", &[("key_id", &key.key_id)], language.text(i18n::KEYS_RENEW), "secondary", None),
                revoke = post_form("/account/keys/revoke", &[("key_id", &key.key_id)], language.text(i18n::GRAPH_REVOKE_KEY), "danger", Some(confirm)),
            ),
        };
        nodes.push(node);
    }

    for grant in assistants::grants(app, account) {
        let status = used_status(grant.used, now);
        let mut node = Node::new(safe_id("app", &grant.client_id), Side::Clients, NodeKind::Assistant, grant.name.clone(), status);
        node.scope = Some(grant_scopes_label(&grant.scopes, language));
        node.last_use = grant.used;
        node.created = Some(grant.created);
        node.logo = grant.kind.logo();
        node.actions = format!(
            "<button type=\"button\" class=\"secondary\" data-open=\"connecter-{kind}\" aria-haspopup=\"dialog\">{manage}</button>{revoke}",
            kind = grant.kind.id(),
            manage = language.text(i18n::AST_MANAGE),
            revoke = post_form("/account/oauth/revoke", &[("client_id", &grant.client_id)], language.text(i18n::AST_REMOVE_ACCESS), "danger", Some(confirm)),
        );
        nodes.push(node);
    }

    // Sources: the memory of the account.
    let owner = is_owner(app, account);
    let readable = app.memory(account).is_some_and(|store| store.state().is_ok());
    let account_db = app.accounts_dir.join(account).join("arcula.db");
    let probe = if account_db.exists() { account_db.clone() } else { app.db_path.clone() };
    let encrypted = arcula_core::store::Store::is_encrypted(&probe);
    let mut storage = Node::new(
        "storage-memory".into(),
        Side::Sources,
        NodeKind::Storage,
        language.text(if encrypted { i18n::GRAPH_SQLCIPHER } else { i18n::GRAPH_SQLITE }).to_string(),
        if readable { Status::Connected } else { Status::Error },
    );
    storage.facts.push((
        language.text(i18n::GRAPH_F_SIZE).to_string(),
        human_size(std::fs::metadata(&probe).map(|meta| meta.len()).unwrap_or(0)),
    ));
    if !readable {
        storage.facts.push((language.text(i18n::GRAPH_F_ERROR).to_string(), language.text(i18n::GRAPH_SQLITE_LOCKED).to_string()));
    }
    if owner {
        storage.actions = format!("<a class=\"btn secondary\" href=\"/storage\">{}</a>", language.text(i18n::GRAPH_STORAGE_SETTINGS));
    }
    nodes.push(storage);

    // Sources: instance-level connections, visible to the owner only.
    if owner {
        let setting = |key: &str| app.store.lock().ok().and_then(|store| store.setting(key).ok().flatten());
        if setting("markdown_active").as_deref() == Some("1") {
            let report: Option<crate::markdown::Report> =
                setting("markdown_last_report").and_then(|text| serde_json::from_str(&text).ok());
            let status = match &report {
                None => Status::Idle,
                Some(report) if report.error.is_some() => Status::Error,
                Some(_) => Status::Connected,
            };
            let mut node = Node::new(
                "storage-markdown".into(),
                Side::Sources,
                NodeKind::Markdown,
                language.text(i18n::GRAPH_KIND_MARKDOWN).to_string(),
                status,
            );
            node.facts.push((language.text(i18n::GRAPH_F_FOLDER).to_string(), setting("markdown_dir").unwrap_or_default()));
            if let Some(report) = &report {
                node.last_use = Some(report.at);
                node.facts.push((
                    language.text(i18n::GRAPH_F_LAST_SYNC).to_string(),
                    language.format(
                        i18n::GRAPH_SYNC_FILES,
                        &[("files", &report.files.to_string()), ("written", &report.written.to_string())],
                    ),
                ));
                if let Some(error) = &report.error {
                    node.facts.push((language.text(i18n::GRAPH_F_ERROR).to_string(), error.clone()));
                }
            }
            node.actions = format!(
                "{}<a class=\"btn secondary\" href=\"/storage\">{}</a>",
                post_form("/storage/markdown", &[("action", "sync")], language.text(i18n::GRAPH_SYNC_NOW), "secondary", None),
                language.text(i18n::GRAPH_STORAGE_SETTINGS),
            );
            nodes.push(node);
        }
        let providers = app.store.lock().ok().and_then(|store| store.list_providers().ok()).unwrap_or_default();
        for (id, name, base_url, model, state, error) in providers {
            let mut node = Node::new(safe_id("provider", &id), Side::Sources, NodeKind::Provider, name, provider_status(&state));
            node.facts.push((language.text(i18n::GRAPH_F_ADDRESS).to_string(), base_url));
            node.facts.push((language.text(i18n::GRAPH_F_MODEL).to_string(), model));
            if let (Some(error), Language::French) = (error.as_deref(), language) {
                node.facts.push((language.text(i18n::GRAPH_F_ERROR).to_string(), error.to_string()));
            } else if error.is_some() {
                node.facts.push((language.text(i18n::GRAPH_F_ERROR).to_string(), language.text(i18n::PROVIDER_FAILED_CHECK).to_string()));
            }
            node.actions = format!(
                "<form method=\"post\" action=\"/providers/test\" class=\"conn-test\" data-ok=\"{ok}\" data-failed=\"{failed}\"><input type=\"hidden\" name=\"id\" value=\"{id}\"><button type=\"submit\" class=\"secondary\">{test}</button></form>{delete}",
                id = escape(&id),
                ok = escape(language.text(i18n::GRAPH_TEST_OK)),
                failed = escape(language.text(i18n::GRAPH_TEST_FAILED)),
                test = language.text(i18n::PROVIDER_TEST),
                delete = post_form("/providers/delete", &[("id", &id)], language.text(i18n::PROVIDER_DELETE), "danger", Some(confirm)),
            );
            nodes.push(node);
        }
    }
    #[cfg(feature = "bots")]
    let mcp_enabled = crate::connections_mcp::collect(app, account, language, &mut nodes);
    #[cfg(not(feature = "bots"))]
    let mcp_enabled = false;
    let mut model = Model::new(nodes);
    model.mcp_enabled = mcp_enabled;
    model
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

fn when(value: Option<i64>, none: &str, language: Language) -> String {
    value.map(|at| day(at, language)).unwrap_or_else(|| none.to_string())
}

fn node_button(node: &Node, language: Language) -> String {
    let side = if node.side == Side::Sources { "sources" } else { "clients" };
    let direction = language.text(if node.side == Side::Sources { i18n::GRAPH_DIR_OUT } else { i18n::GRAPH_DIR_IN });
    let aria = language.format(
        i18n::GRAPH_NODE_ARIA,
        &[
            ("name", &escape(&node.label)),
            ("kind", node.kind.label(language)),
            ("direction", direction),
            ("status", node.status.label(language)),
        ],
    );
    format!(
        "<li><button type=\"button\" class=\"node\" id=\"node-{id}\" data-node=\"{id}\" data-side=\"{side}\" data-status=\"{status}\" aria-controls=\"panel-{id}\" aria-expanded=\"false\" aria-label=\"{aria}\">\
<span class=\"n-kind\">{logo}{kind}</span><strong class=\"n-name\">{name}</strong><span class=\"n-status\"><span aria-hidden=\"true\">{mark}</span> {state}</span></button></li>",
        id = node.id,
        status = node.status.id(),
        logo = node.logo,
        kind = node.kind.label(language),
        name = escape(&node.label),
        mark = node.status.mark(),
        state = node.status.label(language),
    )
}

fn panel(node: &Node, model: &Model, language: Language) -> String {
    let mut rows: Vec<(String, String)> = vec![(
        language.text(i18n::GRAPH_F_STATUS).to_string(),
        format!("{} {}", node.status.mark(), node.status.label(language)),
    )];
    if let Some(scope) = &node.scope {
        rows.push((language.text(i18n::GRAPH_F_ACCESS).to_string(), scope.clone()));
    }
    if matches!(node.kind, NodeKind::Key | NodeKind::Assistant) {
        rows.push((language.text(i18n::GRAPH_F_LAST_USE).to_string(), when(node.last_use, language.text(i18n::GRAPH_NEVER), language)));
    }
    if node.kind == NodeKind::Key {
        let ends = match node.expires {
            None => language.text(i18n::GRAPH_NO_END).to_string(),
            Some(at) if node.expired => format!("{} ({})", date_label(at, language), language.text(i18n::GRAPH_EXPIRED)),
            Some(at) => date_label(at, language),
        };
        rows.push((language.text(i18n::GRAPH_F_ENDS).to_string(), ends));
    }
    if let Some(at) = node.created {
        rows.push((language.text(i18n::GRAPH_F_CREATED).to_string(), day(at, language)));
    }
    rows.extend(node.facts.iter().cloned());
    let list: String = rows
        .iter()
        .map(|(name, value)| format!("<dt>{}</dt><dd>{}</dd>", escape(name), escape(value)))
        .collect();
    format!(
        "<section class=\"conn-panel\" id=\"panel-{id}\" data-panel=\"{id}\" aria-labelledby=\"panel-{id}-h\" tabindex=\"-1\" hidden>\
<div class=\"conn-panel-head\"><div><h3 id=\"panel-{id}-h\">{name}</h3><p class=\"muted\">{kind}</p></div>\
<button type=\"button\" class=\"secondary small\" data-panel-close=\"{id}\">{close}</button></div>\
<dl>{list}</dl>{relation}<div class=\"conn-actions\">{actions}</div><p class=\"conn-result\" aria-live=\"polite\"></p></section>",
        id = node.id,
        name = escape(&node.label),
        kind = node.kind.label(language),
        close = language.text(i18n::GRAPH_CLOSE_PANEL),
        actions = node.actions,
        relation = if node.kind == NodeKind::Mcp { String::new() } else { relation(node, model, language) },
    )
}

/// What a client can reach through Scribe, and which clients use a source. The gateway
/// (#270) does not exist yet: the choices are shown disabled and carry no state.
fn relation(node: &Node, model: &Model, language: Language) -> String {
    let planned = language.format(i18n::GRAPH_GATEWAY_PLANNED, &[("ref", "#270")]);
    if node.side == Side::Clients {
        let rows: String = model
            .side(Side::Sources)
            .iter()
            .map(|source| {
                format!(
                    "<li><strong>{name}</strong><span><label><input type=\"checkbox\" disabled> {read}</label> <label><input type=\"checkbox\" disabled> {write}</label></span></li>",
                    name = escape(&source.label),
                    read = language.text(i18n::GRAPH_TOOLS_READ),
                    write = language.text(i18n::GRAPH_TOOLS_WRITE),
                )
            })
            .collect();
        format!(
            "<div class=\"conn-relation\" data-planned=\"270\"><h4>{} <span class=\"badge\">{planned_word}</span></h4><p class=\"muted\">{planned}</p><ul class=\"conn-tools\">{rows}</ul></div>",
            language.text(i18n::GRAPH_TOOLS_TITLE),
            planned_word = language.text(i18n::GRAPH_PLANNED),
        )
    } else {
        format!(
            "<div class=\"conn-relation\" data-planned=\"270\"><h4>{} <span class=\"badge\">{planned_word}</span></h4><p class=\"muted\">{planned}</p></div>",
            language.text(i18n::GRAPH_USED_BY_TITLE),
            planned_word = language.text(i18n::GRAPH_PLANNED),
        )
    }
}

fn column(model: &Model, side: Side, language: Language) -> String {
    let (nodes, hidden) = model.drawn(side, GRAPH_CAP);
    let (heading_id, heading, add_label, dialog, none) = match side {
        Side::Sources => ("conn-sources-h", i18n::GRAPH_OUT, i18n::GRAPH_ADD_OUT, "ajouter-source", i18n::GRAPH_NONE_OUT),
        Side::Clients => ("conn-clients-h", i18n::GRAPH_IN, i18n::GRAPH_ADD_IN, "ajouter-client", i18n::GRAPH_NONE_IN),
    };
    let mut items: String = nodes.iter().map(|node| node_button(node, language)).collect();
    if nodes.is_empty() {
        items.push_str(&format!("<li class=\"empty muted\">{}</li>", language.text(none)));
    }
    if hidden > 0 {
        items.push_str(&format!(
            "<li class=\"more muted\">{}</li>",
            language.format(i18n::GRAPH_MORE, &[("count", &hidden.to_string())])
        ));
    }
    items.push_str(&format!(
        "<li><button type=\"button\" class=\"conn-add secondary\" data-open=\"{dialog}\" aria-haspopup=\"dialog\" aria-label=\"{aria}\">{plus}<span>{text}</span></button></li>",
        aria = language.text(add_label),
        plus = crate::ui::icon("plus"),
        text = language.text(i18n::GRAPH_ADD),
    ));
    let class = if side == Side::Sources { "sources" } else { "clients" };
    format!(
        "<div class=\"conn-col {class}\" role=\"group\" aria-labelledby=\"{heading_id}\"><h3 id=\"{heading_id}\">{}</h3><ul>{items}</ul></div>",
        language.text(heading)
    )
}

fn chooser_item(inner: &str, hint: &str, attrs: &str, tag: &str) -> String {
    format!("<li><{tag} class=\"choice\" {attrs}><span class=\"c-name\">{inner}</span><span class=\"muted\">{hint}</span></{tag}></li>")
}

fn client_chooser(language: Language) -> String {
    let mut items = chooser_item(
        &format!("{}{}", crate::ui::icon("plug"), language.text(i18n::KEYS_KEY)),
        language.text(i18n::GRAPH_CHOOSE_KEY_HINT),
        "type=\"button\" data-open=\"nouvelle-cle\" aria-haspopup=\"dialog\"",
        "button",
    );
    for kind in KINDS {
        items.push_str(&chooser_item(
            &format!("{}{}", kind.logo(), kind.name(language)),
            kind.detail(language),
            &format!("type=\"button\" data-open=\"connecter-{}\" aria-haspopup=\"dialog\"", kind.id()),
            "button",
        ));
    }
    format!("<p class=\"muted\">{}</p><ul class=\"choices\">{items}</ul>", language.text(i18n::GRAPH_CHOOSE_INTRO_IN))
}

fn source_chooser(owner: bool, mcp: bool, language: Language) -> String {
    let mut items = String::new();
    #[cfg(feature = "bots")]
    if mcp {
        items.push_str(&crate::connections_mcp::chooser_item(language));
        items.push_str(&chooser_item(
            language.text(crate::i18n::harness::CONNECTIONS_NAME),
            language.text(crate::i18n::harness::CONNECTIONS_HINT),
            "href=\"/harnesses\"",
            "a",
        ));
    }
    #[cfg(not(feature = "bots"))]
    let _ = mcp;
    for (name, hint, href) in [
        (i18n::GRAPH_KIND_PROVIDER, i18n::GRAPH_CHOOSE_PROVIDER_HINT, "/providers"),
        (i18n::GRAPH_KIND_MARKDOWN, i18n::GRAPH_CHOOSE_MARKDOWN_HINT, "/storage"),
    ] {
        if owner {
            items.push_str(&chooser_item(language.text(name), language.text(hint), &format!("href=\"{href}\""), "a"));
        } else {
            items.push_str(&chooser_item(
                language.text(name),
                language.text(i18n::GRAPH_OWNER_ONLY),
                "aria-disabled=\"true\" data-disabled",
                "span",
            ));
        }
    }
    for planned in PLANNED {
        // The registry of MCP servers exists: its entry is the enabled one above.
        if mcp && planned.ticket == 265 {
            continue;
        }
        let ticket = language.format(i18n::GRAPH_TICKET, &[("ref", &format!("#{}", planned.ticket))]);
        items.push_str(&format!(
            "<li><button type=\"button\" class=\"choice\" disabled data-planned=\"{n}\"><span class=\"c-name\">{name} <span class=\"badge\">{planned}</span></span><span class=\"muted\">{ticket}</span></button> \
<a class=\"touch\" href=\"{ISSUES}/{n}\" target=\"_blank\" rel=\"noopener\">{ticket}</a></li>",
            n = planned.ticket,
            name = language.text(planned.name),
            planned = language.text(i18n::GRAPH_PLANNED),
        ));
    }
    format!("<p class=\"muted\">{}</p><ul class=\"choices\">{items}</ul>", language.text(i18n::GRAPH_CHOOSE_INTRO_OUT))
}

fn table(model: &Model, language: Language) -> String {
    let mut rows = String::new();
    for node in &model.nodes {
        let direction = language.text(if node.side == Side::Sources { i18n::GRAPH_DIR_OUT } else { i18n::GRAPH_DIR_IN });
        let ends = match (node.kind, node.expires) {
            (NodeKind::Key, None) => language.text(i18n::GRAPH_NO_END).to_string(),
            (_, Some(at)) => date_label(at, language),
            _ => "—".to_string(),
        };
        let used = if matches!(node.kind, NodeKind::Key | NodeKind::Assistant | NodeKind::Markdown) {
            when(node.last_use, language.text(i18n::GRAPH_NEVER), language)
        } else {
            "—".to_string()
        };
        rows.push_str(&format!(
            "<tr data-row=\"{id}\"><td data-label=\"{c_name}\">{name}<br><span class=\"muted\">{direction}</span></td><td data-label=\"{c_type}\">{kind}</td><td data-label=\"{c_state}\">{mark} {state}</td><td data-label=\"{c_access}\">{scope}</td>\
<td data-label=\"{c_dates}\"><div class=\"dates\"><span><b>{c_use}</b> {used}</span><span><b>{c_end}</b> {ends}</span></div></td>\
<td data-label=\"{c_action}\"><button type=\"button\" class=\"secondary small\" data-node-open=\"{id}\" aria-label=\"{aria}\">{c_action}</button></td></tr>",
            id = node.id,
            c_name = language.text(i18n::GRAPH_COL_NAME),
            c_type = language.text(i18n::GRAPH_COL_TYPE),
            c_state = language.text(i18n::GRAPH_F_STATUS),
            c_access = language.text(i18n::GRAPH_F_ACCESS),
            c_dates = language.text(i18n::KEYS_DATES),
            c_use = language.text(i18n::GRAPH_F_LAST_USE),
            c_end = language.text(i18n::GRAPH_F_ENDS),
            c_action = language.text(i18n::GRAPH_COL_ACTION),
            name = escape(&node.label),
            kind = node.kind.label(language),
            mark = node.status.mark(),
            state = node.status.label(language),
            scope = escape(node.scope.as_deref().unwrap_or("—")),
            aria = language.format(i18n::GRAPH_DETAILS_OF, &[("name", &escape(&node.label))]),
        ));
    }
    let head: String = [
        i18n::GRAPH_COL_NAME,
        i18n::GRAPH_COL_TYPE,
        i18n::GRAPH_F_STATUS,
        i18n::GRAPH_F_ACCESS,
        i18n::KEYS_DATES,
        i18n::GRAPH_COL_ACTION,
    ]
    .into_iter()
    .map(|label| format!("<th>{}</th>", language.text(label)))
    .collect();
    format!(
        "<section class=\"conn-list\" aria-labelledby=\"conn-list-h\"><h2 id=\"conn-list-h\">{title}</h2>\
<div class=\"table-wrap\" tabindex=\"0\" role=\"region\" aria-label=\"{aria}\"><table class=\"cards-table\"><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table></div></section>",
        title = language.text(i18n::GRAPH_LIST_TITLE),
        aria = language.text(i18n::GRAPH_LIST_ARIA),
    )
}

fn legend(language: Language) -> String {
    let items: String = [Status::Connected, Status::Idle, Status::Error, Status::Revoked, Status::Disabled]
        .into_iter()
        .map(|status| {
            format!(
                "<li><svg class=\"swatch s-{id}\" viewBox=\"0 0 40 8\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M2 4H38\"/></svg><span aria-hidden=\"true\">{mark}</span> {label}</li>",
                id = status.id(),
                mark = status.mark(),
                label = status.label(language),
            )
        })
        .collect();
    format!(
        "<ul class=\"conn-legend\" aria-label=\"{}\">{items}</ul><p class=\"muted conn-note\">{} {}</p>",
        language.text(i18n::GRAPH_LEGEND),
        language.text(i18n::GRAPH_LEGEND_IDLE),
        language.text(i18n::GRAPH_LEGEND_ERROR),
    )
}

#[cfg(feature = "bots")]
fn mcp_script(model: &Model, language: Language) -> String {
    if model.mcp_enabled { crate::connections_mcp::script(language) } else { String::new() }
}

#[cfg(not(feature = "bots"))]
fn mcp_script(_model: &Model, _language: Language) -> String {
    String::new()
}

/// The map, its panels, the two choosers and the plain list.
pub(crate) fn render(app: &App, account: &str, language: Language) -> String {
    let model = gather(app, account, language);
    render_model(&model, is_owner(app, account), language)
}

pub(crate) fn render_model(model: &Model, owner: bool, language: Language) -> String {
    let panels: String = model.nodes.iter().map(|node| panel(node, model, language)).collect();
    let choosers = format!(
        "{}{}",
        window("ajouter-client", language.text(i18n::GRAPH_CHOOSE_IN), &client_chooser(language), language),
        window("ajouter-source", language.text(i18n::GRAPH_CHOOSE_OUT), &source_chooser(owner, model.mcp_enabled, language), language),
    );
    #[cfg(feature = "bots")]
    let choosers = if model.mcp_enabled {
        format!("{choosers}{}", crate::connections_mcp::dialog(language))
    } else {
        choosers
    };
    format!(
        "<style>{CSS}</style>\
<section class=\"conn-graph\" id=\"conn-graph\" aria-labelledby=\"conn-graph-h\">\
<h2 id=\"conn-graph-h\">{title}</h2><p class=\"muted\">{hint}</p>\
<div class=\"conn-map\" id=\"conn-map\" role=\"group\" aria-label=\"{aria}\">\
<svg class=\"conn-edges\" aria-hidden=\"true\" focusable=\"false\"></svg>\
{out}<div class=\"conn-centre\"><div class=\"hub\" id=\"conn-hub\">Scribe</div></div>{inbound}</div>\
{legend}<div class=\"conn-panels\" id=\"conn-panels\">{panels}</div></section>\
{table}{choosers}<script>{SCRIPT}</script>{mcp_script}",
        title = language.text(i18n::GRAPH_TITLE),
        hint = language.text(i18n::GRAPH_HINT),
        aria = language.text(i18n::GRAPH_MAP_ARIA),
        out = column(model, Side::Sources, language),
        inbound = column(model, Side::Clients, language),
        legend = legend(language),
        table = table(model, language),
        mcp_script = mcp_script(model, language),
    )
}

const CSS: &str = r#"
.conn-graph { margin: 1rem 0 1.5rem; }
.conn-map { position: relative; display: grid; grid-template-columns: minmax(0, 1fr) minmax(6rem, 9rem) minmax(0, 1fr); gap: 1.25rem 3.5rem; align-items: center; padding: .5rem 0; }
.conn-edges { position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none; overflow: visible; z-index: 0; }
.conn-col, .conn-centre { position: relative; z-index: 1; min-width: 0; }
.conn-col h3 { font-size: 1rem; margin: 0 0 .6rem; color: var(--muted); font-weight: 600; }
.conn-col ul { list-style: none; margin: 0; padding: 0; display: grid; gap: .6rem; }
.conn-col .empty, .conn-col .more { font-size: .92rem; padding: .25rem 0; }
.hub { background: var(--accent); color: var(--btn-ink); font-weight: 700; font-size: 1.25rem; text-align: center; padding: 1.1rem .75rem; border-radius: var(--radius); box-shadow: var(--shadow); }
.node { display: grid; grid-template-columns: minmax(0, 1fr); overflow-wrap: anywhere; gap: .1rem; width: 100%; min-height: 3.25rem; text-align: left; font: inherit; color: var(--ink); background: var(--surface); border: 1px solid var(--line-strong); border-left-width: 6px; border-radius: 12px; padding: .55rem .8rem; cursor: pointer; }
.node[data-status="connected"] { border-left-color: var(--ok); }
.node[data-status="idle"] { border-left-color: var(--line-strong); border-left-style: dashed; }
.node[data-status="error"] { border-left-color: var(--bad); }
.node[data-status="revoked"] { border-left-color: var(--muted); border-left-style: dotted; }
.node[data-status="revoked"] .n-name { text-decoration: line-through; }
.node[aria-expanded="true"] { background: var(--hl); border-color: var(--accent); }
.node:focus-visible, .conn-add:focus-visible, .conn-panel:focus-visible, .choice:focus-visible { outline: 3px solid var(--accent); outline-offset: 2px; }
.n-kind { font-size: .85rem; color: var(--muted); display: flex; gap: .35rem; align-items: center; }
.n-kind svg { width: 1.1em; height: 1.1em; fill: currentColor; flex: none; }
.n-name { overflow-wrap: anywhere; }
.n-status { font-size: .9rem; }
.node[data-status="error"] .n-status { color: var(--bad); }
.node[data-status="connected"] .n-status { color: var(--ok); }
.conn-add { display: inline-flex; gap: .4rem; align-items: center; justify-content: center; min-height: 2.75rem; min-width: 2.75rem; width: 100%; }
.conn-add .ic { width: 1.1em; height: 1.1em; }
.edge { fill: none; stroke-width: 2.5; }
.s-connected, .edge.s-connected, .m-connected { stroke: var(--ok); }
.s-idle, .edge.s-idle, .m-idle { stroke: var(--line-strong); }
.s-error, .edge.s-error, .m-error { stroke: var(--bad); }
.s-revoked, .edge.s-revoked, .m-revoked { stroke: var(--muted); }
.s-disabled, .edge.s-disabled, .m-disabled { stroke: var(--muted); }
.edge.s-disabled, .swatch.s-disabled path { stroke-dasharray: 10 4 2 4; }
.node[data-status="disabled"] { border-left-color: var(--muted); border-left-style: double; }
.edge.s-idle, .swatch.s-idle path { stroke-dasharray: 7 6; }
.edge.s-error, .swatch.s-error path { stroke-dasharray: 2 5; stroke-linecap: round; stroke-width: 3.5; }
.edge.s-revoked, .swatch.s-revoked path { stroke-dasharray: 1 6 12 6; }
.swatch { width: 2.6rem; height: .6rem; flex: none; }
.swatch path { fill: none; stroke-width: 2.5; }
.mark-fill { stroke-width: 0; }
.mk-connected { fill: var(--ok); } .mk-idle { fill: var(--line-strong); } .mk-error { fill: var(--bad); } .mk-revoked { fill: var(--muted); } .mk-disabled { fill: var(--muted); }
.edge-sign { stroke-width: 2.5; stroke-linecap: round; fill: none; }
.conn-legend { list-style: none; display: flex; flex-wrap: wrap; gap: .4rem 1.4rem; padding: 0; margin: .5rem 0 .2rem; }
.conn-legend li { display: flex; align-items: center; gap: .4rem; }
.conn-note { font-size: .9rem; margin-top: 0; }
.conn-panel { border: 1px solid var(--line-strong); border-radius: var(--radius); background: var(--surface); padding: .9rem 1rem; margin-top: 1rem; }
.conn-panel[hidden] { display: none; }
.conn-panel-head { display: flex; gap: 1rem; justify-content: space-between; align-items: flex-start; flex-wrap: wrap; }
.conn-panel h3 { margin: 0; overflow-wrap: anywhere; }
.conn-panel p { margin: .1rem 0; }
.conn-panel dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: .3rem 1rem; margin: .8rem 0; }
.conn-panel dt { color: var(--muted); }
.conn-panel dd { margin: 0; overflow-wrap: anywhere; }
.conn-relation { margin: .8rem 0; }
.conn-relation h4 { margin: 0 0 .3rem; }
.conn-tools { list-style: none; padding: 0; margin: .4rem 0 0; display: grid; gap: .4rem; }
.conn-tools li { display: grid; gap: .1rem; }
.conn-tools span { display: flex; flex-wrap: wrap; gap: .2rem 1.2rem; }
.conn-tools label { display: inline-flex; gap: .4rem; align-items: center; min-height: 2.25rem; opacity: .75; }
.conn-actions { display: flex; gap: .6rem; flex-wrap: wrap; align-items: center; }
.conn-actions form { margin: 0; }
.conn-actions .btn { display: inline-flex; align-items: center; min-height: 2.75rem; }
.conn-actions button[data-confirm].asking { outline: 3px solid var(--bad); outline-offset: 2px; }
.conn-result:empty { display: none; }
.conn-list { margin-top: 1.5rem; }
.choices { list-style: none; margin: .8rem 0 0; padding: 0; display: grid; gap: .55rem; }
.choice { display: grid; gap: .15rem; width: 100%; text-align: left; font: inherit; color: var(--ink); background: var(--surface); border: 1px solid var(--line-strong); border-radius: 12px; padding: .65rem .85rem; min-height: 3rem; text-decoration: none; cursor: pointer; }
.choice[disabled], .choice[aria-disabled="true"] { opacity: .65; cursor: not-allowed; border-style: dashed; }
.choice .c-name { display: flex; gap: .5rem; align-items: center; font-weight: 600; flex-wrap: wrap; }
.choice .c-name svg { width: 1.2em; height: 1.2em; fill: currentColor; stroke: none; flex: none; }
.choices li > a.touch { display: inline-block; padding: .4rem 0; }
@media (max-width: 760px) {
  .conn-map { grid-template-columns: minmax(0, 1fr); gap: 1.1rem; }
  .conn-col, .conn-centre { padding-left: 28px; }
  .conn-col h3 { margin-left: -28px; }
}
"#;

const SCRIPT: &str = r#"
(function () {
  var root = document.getElementById("conn-graph");
  if (!root) { return; }
  var map = document.getElementById("conn-map"), svg = map.querySelector(".conn-edges"), hub = document.getElementById("conn-hub");
  var nodes = [].slice.call(map.querySelectorAll(".node"));
  var narrow = window.matchMedia("(max-width: 760px)");
  var NS = "http://www.w3.org/2000/svg";
  function make(name, attrs) {
    var node = document.createElementNS(NS, name);
    Object.keys(attrs).forEach(function (key) { node.setAttribute(key, attrs[key]); });
    return node;
  }
  function arrow(defs, status) {
    var marker = make("marker", { id: "arrow-" + status, viewBox: "0 0 10 10", refX: "9", refY: "5", markerWidth: "7", markerHeight: "7", orient: "auto-start-reverse" });
    marker.appendChild(make("path", { d: "M0 1L10 5L0 9z", "class": "mark-fill mk-" + status }));
    defs.appendChild(marker);
  }
  function sign(group, status, x, y) {
    if (status === "revoked") {
      group.appendChild(make("path", { d: "M" + (x - 5) + " " + (y - 5) + "L" + (x + 5) + " " + (y + 5) + "M" + (x + 5) + " " + (y - 5) + "L" + (x - 5) + " " + (y + 5), "class": "edge-sign s-revoked" }));
    } else if (status === "error") {
      group.appendChild(make("path", { d: "M" + x + " " + (y - 7) + "V" + (y + 1) + "M" + x + " " + (y + 6) + "V" + (y + 6.5), "class": "edge-sign s-error" }));
    }
  }
  function draw() {
    while (svg.firstChild) { svg.removeChild(svg.firstChild); }
    var box = map.getBoundingClientRect(), hubBox = hub.getBoundingClientRect();
    svg.setAttribute("viewBox", "0 0 " + box.width + " " + box.height);
    var defs = make("defs", {});
    ["connected", "idle", "error", "revoked", "disabled"].forEach(function (status) { arrow(defs, status); });
    svg.appendChild(defs);
    var hubY = hubBox.top + hubBox.height / 2 - box.top;
    if (narrow.matches) {
      var trunk = hubBox.left - box.left + 10;
      var first = hubBox.top - box.top, last = hubBox.top - box.top;
      nodes.forEach(function (node) { var r = node.getBoundingClientRect(); last = Math.max(last, r.top + r.height / 2 - box.top); first = Math.min(first, r.top + r.height / 2 - box.top); });
      svg.appendChild(make("path", { d: "M" + trunk + " " + first + "V" + last, "class": "edge s-idle", style: "stroke-dasharray:none;opacity:.5" }));
      nodes.forEach(function (node) {
        var r = node.getBoundingClientRect(), status = node.dataset.status, y = r.top + r.height / 2 - box.top, out = node.dataset.side === "sources";
        var from = out ? trunk : r.left - box.left, to = out ? r.left - box.left : trunk;
        svg.appendChild(make("path", { d: "M" + from + " " + y + "H" + to, "class": "edge s-" + status, "marker-end": "url(#arrow-" + status + ")" }));
        sign(svg, status, (from + to) / 2, y);
      });
      return;
    }
    nodes.forEach(function (node) {
      var r = node.getBoundingClientRect(), status = node.dataset.status, out = node.dataset.side === "sources";
      var ny = r.top + r.height / 2 - box.top, x1, x2;
      // A source: Scribe to the node. A client: the node to Scribe.
      var y1, y2;
      if (out) { x1 = hubBox.left - box.left; y1 = hubY; x2 = r.right - box.left; y2 = ny; }
      else { x1 = r.left - box.left; y1 = ny; x2 = hubBox.right - box.left; y2 = hubY; }
      var mid = (x1 + x2) / 2;
      svg.appendChild(make("path", { d: "M" + x1 + " " + y1 + "C" + mid + " " + y1 + " " + mid + " " + y2 + " " + x2 + " " + y2, "class": "edge s-" + status, "marker-end": "url(#arrow-" + status + ")" }));
      sign(svg, status, mid, (y1 + y2) / 2);
    });
  }
  var queued = null;
  function later() { if (queued) { cancelAnimationFrame(queued); } queued = requestAnimationFrame(function () { queued = null; draw(); }); }
  draw();
  window.addEventListener("resize", later);
  if (narrow.addEventListener) { narrow.addEventListener("change", later); }
  if (window.ResizeObserver) { new ResizeObserver(later).observe(map); }
  if (document.fonts && document.fonts.ready) { document.fonts.ready.then(later); }

  var panels = [].slice.call(root.querySelectorAll(".conn-panel"));
  function select(id, focus) {
    panels.forEach(function (panel) { panel.hidden = panel.dataset.panel !== id; });
    nodes.forEach(function (node) { node.setAttribute("aria-expanded", node.dataset.node === id ? "true" : "false"); });
    var panel = document.getElementById("panel-" + id);
    if (panel && focus) { panel.scrollIntoView({ block: "nearest" }); panel.focus({ preventScroll: true }); }
  }
  nodes.forEach(function (node) {
    node.addEventListener("click", function () {
      var open = node.getAttribute("aria-expanded") === "true";
      if (open) { select("", false); } else { select(node.dataset.node, true); }
    });
  });
  [].forEach.call(document.querySelectorAll("[data-node-open]"), function (button) {
    button.addEventListener("click", function () { select(button.dataset.nodeOpen, true); });
  });
  [].forEach.call(root.querySelectorAll("[data-panel-close]"), function (button) {
    button.addEventListener("click", function () {
      var id = button.dataset.panelClose, node = document.getElementById("node-" + id);
      select("", false);
      if (node) { node.focus(); }
    });
  });

  // Arrow keys: up and down inside a side, left and right across the two sides.
  function column(side) { return nodes.filter(function (node) { return node.dataset.side === side; }); }
  map.addEventListener("keydown", function (event) {
    var node = event.target.closest && event.target.closest(".node");
    if (!node) { return; }
    var side = node.dataset.side, same = column(side), other = column(side === "sources" ? "clients" : "sources"), at = same.indexOf(node), next = null;
    if (event.key === "ArrowDown") { next = same[Math.min(at + 1, same.length - 1)]; }
    else if (event.key === "ArrowUp") { next = same[Math.max(at - 1, 0)]; }
    else if (event.key === "Home") { next = same[0]; }
    else if (event.key === "End") { next = same[same.length - 1]; }
    else if ((event.key === "ArrowRight" && side === "sources") || (event.key === "ArrowLeft" && side === "clients")) { next = other[Math.min(at, other.length - 1)]; }
    if (next) { event.preventDefault(); next.focus(); }
  });

  // A destructive button asks twice.
  root.addEventListener("click", function (event) {
    var button = event.target.closest && event.target.closest("button[data-confirm]");
    if (!button) { return; }
    if (button.classList.contains("asking")) { return; }
    event.preventDefault();
    button.dataset.label = button.textContent;
    button.textContent = button.dataset.confirm;
    button.classList.add("asking");
    button.addEventListener("blur", function () { button.textContent = button.dataset.label; button.classList.remove("asking"); }, { once: true });
  });

  // Testing a provider stays on the page.
  var texts = {
    testing: document.documentElement.lang === "fr" ? "Test en cours…" : "Testing…"
  };
  [].forEach.call(root.querySelectorAll("form.conn-test"), function (form) {
    form.addEventListener("submit", function (event) {
      event.preventDefault();
      var result = form.closest(".conn-panel").querySelector(".conn-result");
      result.textContent = texts.testing;
      var cookie = document.cookie.match(/(?:^|; )arcula_csrf=([^;]+)/);
      var body = new URLSearchParams({ csrf: cookie ? decodeURIComponent(cookie[1]) : "", id: form.elements.id.value });
      fetch("/providers/test", { method: "POST", body: body, credentials: "same-origin", headers: { "X-Requested-With": "fetch" } })
        .then(function (answer) { if (!answer.ok || answer.redirected) { throw new Error("session"); } return answer.json(); })
        .then(function (data) { result.textContent = data.ok ? form.dataset.ok.replace("{count}", data.count) : (form.dataset.failed + " " + (data.error || "")); })
        .catch(function () { result.textContent = form.dataset.failed; });
    });
  });
})();
"#;

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 24 * 3600;

    fn node(id: &str, side: Side, status: Status) -> Node {
        Node::new(id.into(), side, NodeKind::Key, id.into(), status)
    }

    #[test]
    fn a_revoked_key_is_revoked_even_when_it_was_used_lately() {
        assert_eq!(key_status(Some(NOW - 5), None, Some(NOW - 10), NOW), Status::Revoked);
    }

    #[test]
    fn an_expired_key_is_an_error_and_an_unexpired_one_follows_its_use() {
        assert_eq!(key_status(None, Some(NOW - 1), Some(NOW - 10), NOW), Status::Error);
        assert_eq!(key_status(None, Some(NOW), None, NOW), Status::Error);
        assert_eq!(key_status(None, Some(NOW + DAY), Some(NOW - DAY), NOW), Status::Connected);
        assert_eq!(key_status(None, None, None, NOW), Status::Idle);
    }

    #[test]
    fn use_older_than_thirty_days_is_idle() {
        assert_eq!(used_status(Some(NOW - 29 * DAY), NOW), Status::Connected);
        assert_eq!(used_status(Some(NOW - 30 * DAY), NOW), Status::Connected);
        assert_eq!(used_status(Some(NOW - 30 * DAY - 1), NOW), Status::Idle);
        assert_eq!(used_status(None, NOW), Status::Idle);
    }

    #[test]
    fn a_provider_status_follows_its_last_test() {
        assert_eq!(provider_status("connecté"), Status::Connected);
        assert_eq!(provider_status("en erreur"), Status::Error);
        assert_eq!(provider_status("non vérifié"), Status::Idle);
        assert_eq!(provider_status("inconnu"), Status::Idle);
    }

    #[test]
    fn revoked_nodes_sink_and_the_order_is_otherwise_kept() {
        let model = Model::new(vec![
            node("a", Side::Clients, Status::Revoked),
            node("b", Side::Clients, Status::Connected),
            node("c", Side::Sources, Status::Idle),
            node("d", Side::Clients, Status::Error),
        ]);
        let inbound: Vec<&str> = model.side(Side::Clients).iter().map(|n| n.id.as_str()).collect();
        assert_eq!(inbound, ["b", "d", "a"]);
        assert_eq!(model.side(Side::Sources).len(), 1);
    }

    #[test]
    fn each_node_has_one_edge_that_carries_its_status_and_direction() {
        let model = Model::new(vec![
            node("out", Side::Sources, Status::Connected),
            node("in", Side::Clients, Status::Revoked),
        ]);
        let edges = model.edges();
        assert_eq!(edges.len(), 2);
        let out = edges.iter().find(|e| e.node == "out").unwrap();
        assert!(out.from_scribe && out.status == Status::Connected);
        let inbound = edges.iter().find(|e| e.node == "in").unwrap();
        assert!(!inbound.from_scribe && inbound.status == Status::Revoked);
    }

    #[test]
    fn the_map_draws_at_most_the_cap_and_counts_the_rest() {
        let nodes: Vec<Node> = (0..11).map(|n| node(&format!("k{n}"), Side::Clients, Status::Idle)).collect();
        let model = Model::new(nodes);
        let (drawn, hidden) = model.drawn(Side::Clients, GRAPH_CAP);
        assert_eq!((drawn.len(), hidden), (8, 3));
        assert_eq!(model.drawn(Side::Sources, GRAPH_CAP).1, 0);
    }

    #[test]
    fn an_id_cannot_break_out_of_an_attribute() {
        let id = safe_id("app", "x\" onmouseover=\"alert(1) <b>");
        assert!(id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert!(id.starts_with("app-"));
    }

    #[test]
    fn the_planned_types_are_the_four_tickets_and_none_is_a_node() {
        let tickets: Vec<u32> = PLANNED.iter().map(|p| p.ticket).collect();
        assert_eq!(tickets, [264, 265, 270, 268]);
        let html = source_chooser(true, false, Language::English);
        assert_eq!(html.matches("disabled data-planned").count(), 4);
        for ticket in tickets {
            assert!(html.contains(&format!("issues/{ticket}\"")), "link to #{ticket}");
            assert!(html.contains(&format!("#{ticket}")));
        }
        assert!(html.contains("Planned"));
        let rendered = render_model(&Model::default(), true, Language::English);
        assert!(!rendered.contains("data-node=\"planned"), "a planned type is never drawn as a node");
    }

    #[test]
    fn the_chooser_leaves_instance_settings_to_the_owner() {
        let owner = source_chooser(true, false, Language::English);
        assert!(owner.contains("href=\"/providers\"") && owner.contains("href=\"/storage\""));
        let guest = source_chooser(false, false, Language::English);
        assert!(!guest.contains("href=\"/providers\"") && guest.contains("Instance owner only"));
    }

    #[test]
    fn rendering_escapes_names_and_is_listed_for_screen_readers() {
        let mut named = node("key-1", Side::Clients, Status::Connected);
        named.label = "<script>alert(1)</script>".into();
        let html = render_model(&Model::new(vec![named]), false, Language::English);
        assert!(!html.contains("<script>alert(1)"));
        assert!(html.contains("&lt;script&gt;alert(1)"));
        assert!(html.contains("<table"));
        assert!(html.contains("data-node-open=\"key-1\""));
        assert!(html.contains("aria-label=\"Add a source or tool\""));
    }

    #[test]
    fn the_page_is_translated_in_both_languages() {
        let model = Model::new(vec![node("key-1", Side::Clients, Status::Idle)]);
        let french = render_model(&model, true, Language::French);
        let english = render_model(&model, true, Language::English);
        assert!(french.contains("Carte des connexions") && french.contains("Prévu"));
        assert!(english.contains("Connection map") && english.contains("Planned"));
        assert!(!english.contains("Carte des connexions"));
    }
}
