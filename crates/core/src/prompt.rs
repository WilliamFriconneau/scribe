// SPDX-License-Identifier: AGPL-3.0-only
//! The complete instructions of a bot: organisation, laws and truths, legacy notes, todo of the
//! branch, shared todo of the domain, then the text set on the bot itself. One function builds
//! them for the chat and for the preview of the Config tab ("what the bot sees"), so the two
//! cannot differ (docs/bots-organisation.md).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

use crate::domain_todo::{domain_todo, DomainTodo, TODO_BUDGET};
use crate::laws::{self, tokens, Effective};
use crate::roles::{self, Roles};
use crate::org::{BotInfo, OrgCache, OrgInput, Organisation, ORG_BUDGET};
use crate::prompt_text as text;
use crate::state::State;
use crate::store::Store;

pub struct PromptInput<'a> {
    pub store: Option<&'a Store>,
    pub state: &'a State,
    pub account: &'a str,
    /// The live tree.
    pub parents: &'a BTreeMap<String, Option<String>>,
    pub labels: &'a BTreeMap<String, String>,
    pub bots: &'a BTreeMap<String, BotInfo>,
    pub general: Option<&'a str>,
    pub viewer: &'a str,
    /// Whether the bot supervises the others and sees their harness and model.
    pub detail: bool,
    /// The text set on the bot.
    pub instructions: Option<&'a str>,
    /// The permanent roles of the folder, resolved.
    pub roles: &'a Roles,
    pub now: i64,
    pub cache: &'a OrgCache,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PromptSection {
    pub name: &'static str,
    pub label: &'static str,
    pub tokens: usize,
    pub budget: usize,
    /// Items left out of the section because of its budget.
    pub omitted: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Prompt {
    pub text: String,
    pub tokens: usize,
    pub sections: Vec<PromptSection>,
    #[serde(skip)]
    pub organisation: Arc<Organisation>,
    pub domain_todo: DomainTodo,
}

/// Builds the instructions from the effective laws of the folder (already resolved).
pub fn assemble(input: &PromptInput<'_>, effective: &Effective) -> Prompt {
    let org_input = OrgInput { parents: input.parents, labels: input.labels, bots: input.bots, general: input.general };
    let organisation = input.cache.get(input.account, &org_input, input.viewer, input.detail, ORG_BUDGET);
    let todo = domain_todo(input.store, input.state, input.account, input.parents, input.labels, input.viewer, TODO_BUDGET, input.now);
    let laws_text = laws::render(effective);

    let environment_text = text::environment();
    let environment_tokens = tokens(&environment_text);
    let roles_text = roles::render(input.roles, roles::ROLES_BUDGET);
    let mut parts: Vec<&str> = vec![organisation.text.as_str(), environment_text.as_str()];
    if !roles_text.is_empty() {
        parts.push(&roles_text);
    }
    if !laws_text.is_empty() {
        parts.push(&laws_text);
    }
    parts.push(todo.text.as_str());
    let own = input.instructions.map(str::trim).filter(|t| !t.is_empty());
    if let Some(own) = own {
        parts.push(own);
    }
    let text_all = parts.join("\n\n");

    let size = &effective.size;
    let mut sections = vec![
        PromptSection { name: "organisation", label: text::SECTION_ORGANISATION, tokens: organisation.tokens, budget: organisation.budget, omitted: organisation.folded.iter().filter(|f| f.reason == "budget").map(|f| f.count).sum() },
        PromptSection { name: "environment", label: text::SECTION_ENVIRONMENT, tokens: environment_tokens, budget: environment_tokens, omitted: 0 },
        PromptSection { name: "roles", label: text::SECTION_ROLES, tokens: tokens(&roles_text), budget: roles::ROLES_BUDGET, omitted: 0 },
        PromptSection { name: "laws", label: text::SECTION_LAWS, tokens: size.laws.tokens, budget: size.laws.budget, omitted: size.laws.omitted },
        PromptSection { name: "truths", label: text::SECTION_TRUTHS, tokens: size.truths.tokens, budget: size.truths.budget, omitted: size.truths.omitted },
        PromptSection { name: "legacy", label: text::SECTION_LEGACY, tokens: size.legacy.tokens, budget: size.legacy.budget, omitted: size.legacy.omitted },
        PromptSection { name: "branch_todo", label: text::SECTION_BRANCH_TODO, tokens: size.todo.tokens, budget: size.todo.budget, omitted: size.todo.omitted },
        PromptSection { name: "domain_todo", label: text::SECTION_DOMAIN_TODO, tokens: todo.tokens, budget: todo.budget, omitted: todo.omitted },
    ];
    if let Some(own) = own {
        sections.push(PromptSection { name: "own", label: text::SECTION_OWN, tokens: tokens(own), budget: 0, omitted: 0 });
    }
    Prompt { tokens: tokens(&text_all), text: text_all, sections, organisation, domain_todo: todo }
}

#[cfg(test)]
mod tests;
