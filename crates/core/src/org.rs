// SPDX-License-Identifier: AGPL-3.0-only
//! The organisation of the bots as the bot itself is told (docs/bots-organisation.md).
//!
//! Every folder has one responsible bot. The ORGANISATION section of the instructions of a bot
//! is a compact tree of the folders of its domain (the root it belongs to), each with the mode of
//! its bot, a "you are here" marker, and the rules of the organisation in one sentence each.
//! Other domains are never expanded: one line per root with a count.
//!
//! The section is computed from the live tree (never from a stored copy), within a token budget,
//! with a fixed truncation order and a notice that says what was folded. It is cached per
//! viewer; the cache key holds a fingerprint of everything the text depends on, so a move, a
//! rename, a retirement or a change of mode or binding is a miss, never a stale answer.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;

use crate::laws::tokens;
use crate::prompt_text as text;

/// Default budget of the section, in estimated tokens (about 700 for 55 folders).
pub const ORG_BUDGET: usize = 700;
/// Other domains listed at most (one line each); more are counted in one notice.
const OTHER_DOMAINS_MAX: usize = 12;

/// What a bot does. The explicit value of a folder wins; without one the place in the tree decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Updates and orders the todo, helps to think, never executes.
    Plan,
    /// Takes the next feasible ticket and finishes it.
    Exec,
    /// Both.
    Hybrid,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Plan => "plan",
            Mode::Exec => "exec",
            Mode::Hybrid => "hybrid",
        }
    }

    pub fn parse(value: &str) -> Option<Mode> {
        match value {
            "plan" => Some(Mode::Plan),
            "exec" => Some(Mode::Exec),
            "hybrid" => Some(Mode::Hybrid),
            _ => None,
        }
    }

    /// The mode of a folder that has no explicit one: root folders and folders that have
    /// sub-folders plan (they are the planners and managers), leaf folders do both.
    pub fn default_for(is_root: bool, has_children: bool) -> Mode {
        if is_root || has_children {
            Mode::Plan
        } else {
            Mode::Hybrid
        }
    }
}

/// What the organisation needs to know of the bot of a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotInfo {
    /// Explicit mode set on the folder (`bots bind --mode`).
    pub mode: Option<Mode>,
    /// The harness the bot runs on (its binding, possibly inherited) and its model.
    pub harness: Option<String>,
    pub model: Option<String>,
    /// The permanent roles the bot wears (inherited ones included).
    pub roles: Vec<String>,
}

/// The live tree and the bots, as the resolver reads them.
#[derive(Clone, Copy)]
pub struct OrgInput<'a> {
    /// `folder -> parent` of the live folders.
    pub parents: &'a BTreeMap<String, Option<String>>,
    /// French (or any) label by folder; a missing label is the name itself.
    pub labels: &'a BTreeMap<String, String>,
    pub bots: &'a BTreeMap<String, BotInfo>,
    pub general: Option<&'a str>,
}

/// The parent of a folder when it is a live folder.
fn live_parent<'a>(parents: &'a BTreeMap<String, Option<String>>, name: &str) -> Option<&'a String> {
    parents.get(name).and_then(|p| p.as_ref()).filter(|p| parents.contains_key(*p))
}

/// The top folder of the domain of `space` (the walk stops at a repeat: a loop has no top).
pub fn domain_root(parents: &BTreeMap<String, Option<String>>, space: &str) -> String {
    let mut seen = BTreeSet::from([space.to_string()]);
    let mut current = space.to_string();
    while let Some(parent) = live_parent(parents, &current) {
        if !seen.insert(parent.clone()) {
            break;
        }
        current = parent.clone();
    }
    current
}

fn children_map(parents: &BTreeMap<String, Option<String>>) -> BTreeMap<String, Vec<String>> {
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for name in parents.keys() {
        if let Some(parent) = live_parent(parents, name) {
            if parent != name {
                children.entry(parent.clone()).or_default().push(name.clone());
            }
        }
    }
    children
}

/// The folders of the domain of `space`, root first (breadth first). This is the one definition
/// of "the domain" used by the shared todo and by the organisation tree.
pub fn domain_folders(parents: &BTreeMap<String, Option<String>>, space: &str) -> Vec<String> {
    let root = domain_root(parents, space);
    let children = children_map(parents);
    let mut order = vec![root.clone()];
    let mut seen = BTreeSet::from([root]);
    let mut index = 0;
    while index < order.len() {
        if let Some(kids) = children.get(&order[index]) {
            for kid in kids {
                if seen.insert(kid.clone()) {
                    order.push(kid.clone());
                }
            }
        }
        index += 1;
    }
    order
}

/// The effective mode of a folder: its explicit mode, else the default of its place in the tree.
pub fn effective_mode(input: &OrgInput<'_>, space: &str) -> Mode {
    if let Some(mode) = input.bots.get(space).and_then(|bot| bot.mode) {
        return mode;
    }
    let is_root = live_parent(input.parents, space).is_none();
    let has_children = input.parents.keys().any(|name| name != space && live_parent(input.parents, name).is_some_and(|p| p == space));
    Mode::default_for(is_root, has_children)
}

/// What the render left out, by folder (never silently).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Folded {
    /// The listed folder under which folders are not listed, or a root for another domain.
    pub under: String,
    pub count: usize,
    /// `budget` (cut to fit) or `other_domain` (never expanded).
    pub reason: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Organisation {
    pub text: String,
    pub tokens: usize,
    /// Tokens of the section if nothing were folded within the domain.
    pub full_tokens: usize,
    pub budget: usize,
    pub mode: Mode,
    pub folders: usize,
    /// Folders of the domain listed.
    pub shown: usize,
    pub folded: Vec<Folded>,
}

struct Layout<'a> {
    input: &'a OrgInput<'a>,
    viewer: &'a str,
    detail: bool,
    children: BTreeMap<String, Vec<String>>,
    root: String,
    domain: Vec<String>,
}

impl Layout<'_> {
    fn label(&self, name: &str) -> String {
        self.input.labels.get(name).filter(|l| !l.trim().is_empty()).cloned().unwrap_or_else(|| name.to_string())
    }

    /// Number of folders in the subtree of `name`, itself included.
    fn size(&self, name: &str) -> usize {
        1 + self.children.get(name).map_or(0, |kids| kids.iter().map(|kid| self.size(kid)).sum())
    }

    fn line(&self, name: &str, depth: usize, hidden: usize, note: &str) -> String {
        let label = self.label(name);
        let mut out = format!("{}- {name}", "  ".repeat(depth));
        if label != name {
            out.push_str(&format!(" ({label})"));
        }
        let mode = effective_mode(self.input, name);
        out.push_str(&format!(" · {}", mode.as_str()));
        if let Some(bot) = self.input.bots.get(name) {
            if !bot.roles.is_empty() {
                out.push_str(&format!(" · {}", text::roles_marker(&bot.roles)));
            }
        }
        if self.detail {
            if let Some(bot) = self.input.bots.get(name) {
                if let Some(harness) = &bot.harness {
                    out.push_str(&format!(" · {harness}"));
                    if let Some(model) = &bot.model {
                        out.push_str(&format!("/{model}"));
                    }
                }
            }
        }
        if name == self.viewer {
            out.push_str(&format!(" {}", text::HERE));
        }
        if !note.is_empty() {
            out.push_str(note);
        }
        if hidden > 0 {
            out.push_str(&format!(" {}", text::hidden_below(hidden)));
        }
        out
    }

    /// Lines of the tree under `name` (itself included), listing only folders of `shown`. The
    /// subtree of `skip` is left out (its line is printed with `skip_note`).
    fn walk(&self, name: &str, depth: usize, shown: &BTreeSet<&str>, skip: Option<(&str, &str)>, out: &mut Vec<String>, folded: &mut Vec<Folded>) {
        if !shown.contains(name) {
            return;
        }
        if let Some((skipped, note)) = skip {
            if skipped == name {
                out.push(self.line(name, depth, 0, note));
                return;
            }
        }
        let kids: Vec<&String> = self.children.get(name).map(|k| k.iter().collect()).unwrap_or_default();
        let hidden: usize = kids.iter().filter(|kid| !shown.contains(kid.as_str())).map(|kid| self.size(kid)).sum();
        out.push(self.line(name, depth, hidden, ""));
        if hidden > 0 {
            folded.push(Folded { under: name.to_string(), count: hidden, reason: "budget" });
        }
        for kid in kids {
            self.walk(kid, depth + 1, shown, skip, out, folded);
        }
    }

    fn render(&self, shown: &BTreeSet<&str>, budget: usize, others: &[(String, usize)], unreachable: usize) -> (String, Vec<Folded>) {
        let mode = effective_mode(self.input, self.viewer);
        let mut out = String::new();
        out.push_str(&format!("## {}\n", text::TITLE));
        for rule in text::RULES {
            out.push_str(rule);
            out.push('\n');
        }
        out.push_str(&format!("{} {}\n", text::MODE_INTRO, text::mode_statement(mode)));
        let mut folded = Vec::new();
        let mut lines = Vec::new();
        let own_children = self.children.get(self.viewer).is_some_and(|k| !k.is_empty());
        if mode == Mode::Plan && own_children {
            // A manager orders and delegates to the bots below it: they come first.
            out.push_str(&format!("{}\n", text::BELOW_TITLE));
            self.walk(self.viewer, 0, shown, None, &mut lines, &mut folded);
            out.push_str(&lines.join("\n"));
            out.push('\n');
            if self.viewer != self.root {
                lines.clear();
                out.push_str(&format!("{}\n", text::REST_TITLE));
                self.walk(&self.root, 0, shown, Some((self.viewer, text::SUBTREE_ABOVE)), &mut lines, &mut Vec::new());
                out.push_str(&lines.join("\n"));
                out.push('\n');
            }
        } else {
            out.push_str(&format!("{}\n", text::TREE_TITLE));
            self.walk(&self.root, 0, shown, None, &mut lines, &mut folded);
            out.push_str(&lines.join("\n"));
            out.push('\n');
        }
        if unreachable > 0 {
            folded.push(Folded { under: self.root.clone(), count: unreachable, reason: "budget" });
        }
        let hidden_total: usize = folded.iter().filter(|f| f.reason == "budget").map(|f| f.count).sum();
        if hidden_total > 0 {
            out.push_str(&format!("{}\n", text::truncated(hidden_total, budget)));
        }
        if !others.is_empty() {
            out.push_str(&format!("{}\n", text::OTHERS_TITLE));
            for (root, count) in others.iter().take(OTHER_DOMAINS_MAX) {
                let label = self.label(root);
                let shown_label = if label == *root { root.clone() } else { format!("{root} ({label})") };
                out.push_str(&format!("- {shown_label} : {}\n", text::folders_count(*count)));
                folded.push(Folded { under: root.clone(), count: *count, reason: "other_domain" });
            }
            if others.len() > OTHER_DOMAINS_MAX {
                let rest: usize = others[OTHER_DOMAINS_MAX..].iter().map(|(_, c)| c).sum();
                out.push_str(&format!("{}\n", text::more_domains(others.len() - OTHER_DOMAINS_MAX, rest)));
                folded.push(Folded { under: String::new(), count: rest, reason: "other_domain" });
            }
        }
        (out.trim_end().to_string(), folded)
    }
}

/// Compute the section for `viewer`. `detail` adds the harness and model of each bot (for the
/// bot that supervises the others). Pure: the cache is [`OrgCache`].
pub fn organisation(input: &OrgInput<'_>, viewer: &str, detail: bool, budget: usize) -> Organisation {
    let children = children_map(input.parents);
    let domain = domain_folders(input.parents, viewer);
    let root = domain[0].clone();
    let layout = Layout { input, viewer, detail, children, root: root.clone(), domain };
    let domain_set: BTreeSet<&str> = layout.domain.iter().map(String::as_str).collect();
    // Folders attached to this domain by name but not reachable from its top (a loop).
    let unreachable = input.parents.keys().filter(|n| !domain_set.contains(n.as_str()) && domain_root(input.parents, n) == root).count();
    // Other domains: one line per root with the number of folders, never expanded.
    let mut by_root: BTreeMap<String, usize> = BTreeMap::new();
    for name in input.parents.keys() {
        if !domain_set.contains(name.as_str()) {
            let top = domain_root(input.parents, name);
            if top != root {
                *by_root.entry(top).or_default() += 1;
            }
        }
    }
    let others: Vec<(String, usize)> = by_root.into_iter().collect();

    // Priority of the folders of the domain: the viewer, its ancestors and its children are never
    // cut; then the siblings; then the other descendants; then the rest. A manager lists the
    // bots below it before its siblings. Within a tier, shallow first, then by name.
    let mode = effective_mode(input, viewer);
    let mut ancestors = BTreeSet::new();
    let mut up = viewer.to_string();
    while let Some(parent) = live_parent(input.parents, &up) {
        if !ancestors.insert(parent.clone()) || *parent == viewer {
            break;
        }
        up = parent.clone();
    }
    let kids: BTreeSet<&str> = layout.children.get(viewer).map(|k| k.iter().map(String::as_str).collect()).unwrap_or_default();
    let siblings: BTreeSet<&str> = live_parent(input.parents, viewer)
        .and_then(|p| layout.children.get(p))
        .map(|k| k.iter().map(String::as_str).filter(|n| *n != viewer).collect())
        .unwrap_or_default();
    let mut below = BTreeSet::new();
    let mut stack: Vec<&str> = vec![viewer];
    while let Some(name) = stack.pop() {
        for kid in layout.children.get(name).into_iter().flatten() {
            if below.insert(kid.as_str()) {
                stack.push(kid);
            }
        }
    }
    let depth_of = |name: &str| {
        let mut depth = 0;
        let mut current = name.to_string();
        let mut guard = 0;
        while let Some(parent) = live_parent(input.parents, &current) {
            depth += 1;
            guard += 1;
            if guard > input.parents.len() {
                break;
            }
            current = parent.clone();
        }
        depth
    };
    let tier = |name: &str| -> u8 {
        if name == viewer || ancestors.contains(name) || kids.contains(name) {
            0
        } else if mode == Mode::Plan {
            if below.contains(name) {
                1
            } else if siblings.contains(name) {
                2
            } else {
                3
            }
        } else if siblings.contains(name) {
            1
        } else if below.contains(name) {
            2
        } else {
            3
        }
    };
    let mut order: Vec<&str> = layout.domain.iter().map(String::as_str).collect();
    order.sort_by_key(|name| (tier(name), depth_of(name), name.to_string()));
    let forced = order.iter().take_while(|name| tier(name) == 0).count().max(1);

    let measure = |count: usize| -> (String, Vec<Folded>, BTreeSet<&str>) {
        let shown: BTreeSet<&str> = order.iter().take(count).copied().collect();
        let (body, folded) = layout.render(&shown, budget, &others, unreachable);
        (body, folded, shown)
    };
    let full = measure(order.len());
    let full_tokens = tokens(&full.0);
    // Largest prefix of the priority order that fits; the forced part is kept whatever it costs.
    let (mut low, mut high) = (forced, order.len());
    while low < high {
        let middle = (low + high).div_ceil(2);
        if tokens(&measure(middle).0) <= budget {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let (body, folded, shown) = measure(low);
    Organisation { tokens: tokens(&body), text: body, full_tokens, budget, mode, folders: input.parents.len(), shown: shown.len(), folded }
}

/// Everything the text depends on, as one number.
fn fingerprint(input: &OrgInput<'_>, viewer: &str, detail: bool, budget: usize) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    viewer.hash(&mut hasher);
    detail.hash(&mut hasher);
    budget.hash(&mut hasher);
    input.general.hash(&mut hasher);
    for (name, parent) in input.parents {
        name.hash(&mut hasher);
        parent.hash(&mut hasher);
        input.labels.get(name).hash(&mut hasher);
        if let Some(bot) = input.bots.get(name) {
            bot.mode.map(Mode::as_str).hash(&mut hasher);
            bot.roles.hash(&mut hasher);
            if detail {
                bot.harness.hash(&mut hasher);
                bot.model.hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

type CacheKey = (String, String, bool);

/// Cache of the computed sections, per account and viewer. An entry is used only when the
/// fingerprint of the live tree, labels, modes and (for the supervisor) bindings is unchanged:
/// a move, rename, retirement or mode change therefore recomputes the text on the next call.
/// [`OrgCache::invalidate`] drops an account at once (the server calls it on folder changes).
#[derive(Default)]
pub struct OrgCache {
    entries: Mutex<HashMap<CacheKey, (u64, Arc<Organisation>)>>,
    hits: AtomicUsize,
    misses: AtomicUsize,
}

impl OrgCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// The cache shared by the chat and the preview.
    pub fn global() -> &'static OrgCache {
        static GLOBAL: OnceLock<OrgCache> = OnceLock::new();
        GLOBAL.get_or_init(OrgCache::new)
    }

    pub fn get(&self, account: &str, input: &OrgInput<'_>, viewer: &str, detail: bool, budget: usize) -> Arc<Organisation> {
        let key = (account.to_string(), viewer.to_string(), detail);
        let stamp = fingerprint(input, viewer, detail, budget);
        {
            let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((seen, found)) = entries.get(&key) {
                if *seen == stamp {
                    self.hits.fetch_add(1, Ordering::Relaxed);
                    return found.clone();
                }
            }
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let fresh = Arc::new(organisation(input, viewer, detail, budget));
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.insert(key, (stamp, fresh.clone()));
        fresh
    }

    /// Forget everything computed for an account.
    pub fn invalidate(&self, account: &str) {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).retain(|key, _| key.0 != account);
    }

    /// `(hits, misses)` since the cache was made.
    pub fn stats(&self) -> (usize, usize) {
        (self.hits.load(Ordering::Relaxed), self.misses.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests;
