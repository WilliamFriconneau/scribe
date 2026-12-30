// SPDX-License-Identifier: AGPL-3.0-only
//! The shared todo of a domain (docs/bots-organisation.md).
//!
//! The domain is the root area a folder belongs to (Perso, Travail, Assistants...). Its shared todo
//! is made of the pinned todo notes and the unfinished tickets flagged for the domain (priority
//! above 0), of every folder of the domain. Every bot of the domain reads it: it is the one
//! read-only exception to the perimeter of a bot, limited to this section.
//!
//! The exception is enforced here, not by the prompt: [`domain_todo`] takes the asking folder
//! and computes the scope itself from the live tree (the folders of its own domain, never
//! another), reads only titles, folders, states and the claim or author, and renders a bounded
//! text. The bot cannot request any other data through it: no body, no comment, no note text,
//! no card that is not flagged.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::laws::{legacy_in, tokens, LegacyKind};
use crate::org::domain_folders;
use crate::prompt_text as text;
use crate::state::State;
use crate::store::Store;

/// Budget of the section, in estimated tokens.
pub const TODO_BUDGET: usize = 400;
/// Characters kept of a title.
const TITLE_CHARS: usize = 80;
/// Flagged tickets read at most.
const TICKETS_MAX: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DomainItem {
    /// `ticket` or `note`.
    pub kind: &'static str,
    pub title: String,
    pub space: String,
    /// A ticket state, or `pinned_note`.
    pub state: String,
    /// Ticket priority; a pinned note counts as 1.
    pub priority: i64,
    /// The claim of a ticket, else its author.
    pub owner: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DomainTodo {
    pub text: String,
    pub tokens: usize,
    pub budget: usize,
    pub total: usize,
    pub omitted: usize,
    /// The top folder of the domain the section was computed for.
    pub domain: String,
    pub items: Vec<DomainItem>,
}

fn clip(title: &str) -> String {
    let flat: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > TITLE_CHARS {
        let cut: String = flat.chars().take(TITLE_CHARS - 1).collect();
        format!("{cut}…")
    } else {
        flat
    }
}

fn line(item: &DomainItem, labels: &BTreeMap<String, String>) -> String {
    let folder = labels.get(&item.space).filter(|l| !l.trim().is_empty()).unwrap_or(&item.space);
    let state = if item.kind == "note" { text::NOTE_STATE.to_string() } else { item.state.clone() };
    let mut out = format!("- [{}] {} · {} · {}", item.priority, item.title, folder, state);
    if let Some(owner) = &item.owner {
        out.push_str(&format!(" · {owner}"));
    }
    out
}
#[allow(clippy::too_many_arguments)]
/// The shared todo of the domain of `viewer`. `parents` is the live tree, `labels` the labels
/// of the folders. A store that cannot be read gives the notes only.
#[allow(clippy::too_many_arguments)]
pub fn domain_todo(
    store: Option<&Store>,
    state: &State,
    account: &str,
    parents: &BTreeMap<String, Option<String>>,
    labels: &BTreeMap<String, String>,
    viewer: &str,
    budget: usize,
    now: i64,
) -> DomainTodo {
    let scope = domain_folders(parents, viewer);
    let domain = scope[0].clone();
    let mut items: Vec<DomainItem> = Vec::new();
    for space in &scope {
        for (kind, note) in legacy_in(state, account, space) {
            if kind == LegacyKind::Todo {
                // Title and folder only: the text of the note is never read here.
                items.push(DomainItem {
                    kind: "note",
                    title: clip(&note.title),
                    space: space.clone(),
                    state: "pinned_note".into(),
                    priority: 1,
                    owner: None,
                    created_at: note.created_at,
                });
            }
        }
    }
    if let Some(store) = store {
        if let Ok(flagged) = store.tickets_flagged(account, &scope, TICKETS_MAX, now) {
            for t in flagged {
                items.push(DomainItem {
                    kind: "ticket",
                    title: clip(&t.title),
                    space: t.space,
                    state: t.state.as_str().to_string(),
                    priority: t.priority,
                    owner: t.claimed_by.map(|who| text::claimed_by(&who)).or(t.author.map(|who| text::created_by(&who))),
                    created_at: t.created_at,
                });
            }
        }
    }
    items.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.created_at.cmp(&b.created_at)).then(a.title.cmp(&b.title)));

    let root_label = labels.get(&domain).filter(|l| !l.trim().is_empty()).cloned().unwrap_or_else(|| domain.clone());
    let head = format!("## {} ({root_label})\n{}\n", text::TODO_TITLE, text::TODO_RULE);
    let mut body = head;
    let mut kept = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let next = format!("{}\n", line(item, labels));
        // Leave room for the notice that counts what is left out, unless this is the last item.
        let reserve = if index + 1 < items.len() { 20 } else { 0 };
        if tokens(&body) + tokens(&next) + reserve > budget {
            break;
        }
        body.push_str(&next);
        kept.push(item.clone());
    }
    let omitted = items.len() - kept.len();
    if items.is_empty() {
        body.push_str(text::TODO_EMPTY);
        body.push('\n');
    }
    if omitted > 0 {
        body.push_str(&text::todo_omitted(omitted, budget));
        body.push('\n');
    }
    let body = body.trim_end().to_string();
    DomainTodo { tokens: tokens(&body), text: body, budget, total: items.len(), omitted, domain, items: kept }
}

#[cfg(test)]
mod tests;
