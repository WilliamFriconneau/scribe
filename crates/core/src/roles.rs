// SPDX-License-Identifier: AGPL-3.0-only
//! Permanent roles (docs/bots-roles.md).
//!
//! A role such as "developer" is defined once and worn by several bots. It is a folder under the
//! `roles` folder of the general (Assistants) root, and everything about it lives in that folder:
//!
//! - its laws and truths (the usual items of the folder);
//! - its skills: named short procedures, rows of kind `skill` (see [`crate::laws::Skill`]);
//! - its working method: the text set on the bot of the folder;
//! - its defaults and limit, in the settings row of the folder: harness, model, effort, mode, and
//!   the tool ceiling (`tool_ceiling`).
//!
//! A folder wears roles through the `roles` setting, inherited from the nearest ancestor that sets
//! it and overridable (an empty list wears none). This module resolves what a folder wears and
//! renders the part of the instructions that is about its roles. The laws and truths of the
//! roles are put in the list by [`crate::laws::effective_with`], after the general ones and
//! before the chain of the folder.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::bots::read::SettingsRow;
use crate::laws::{self, tokens, Notice, RoleItems, Skill, Tree};
use crate::org::Mode;
use crate::state::State;

/// Name of the folder, child of the general folder, whose children are the roles.
pub const ROLES_SPACE: &str = "roles";
/// Budget of the roles section of the instructions, in estimated tokens.
pub const ROLES_BUDGET: usize = 600;
/// Characters of the working method kept in the instructions.
const METHOD_CHARS: usize = 600;
/// Characters of a skill procedure returned by `skill_read`.
pub const SKILL_READ_CHARS: usize = 4000;

/// The role folders of the account: the children of the `roles` folder of the general folder.
pub fn role_spaces(tree: &Tree) -> Vec<String> {
    let (Some(general), true) = (tree.general.as_deref(), tree.parents.contains_key(ROLES_SPACE)) else { return Vec::new() };
    if tree.parents.get(ROLES_SPACE).and_then(|p| p.as_deref()) != Some(general) {
        return Vec::new();
    }
    tree.parents.iter().filter(|(_, parent)| parent.as_deref() == Some(ROLES_SPACE)).map(|(name, _)| name.clone()).collect()
}

/// The roles a folder wears: its own setting, else the nearest ancestor's. Returns the names as
/// written and the folder that set them. Names are not checked against the role folders.
pub fn worn_names(parents: &BTreeMap<String, Option<String>>, settings: &BTreeMap<String, SettingsRow>, space: &str) -> (Vec<String>, Option<String>) {
    let mut current = space.to_string();
    let mut seen = BTreeSet::new();
    loop {
        if let Some(list) = settings.get(&current).and_then(|row| row.roles.clone()) {
            return (list, Some(current));
        }
        if !seen.insert(current.clone()) {
            return (Vec::new(), None);
        }
        match parents.get(&current).cloned().flatten().filter(|p| parents.contains_key(p)) {
            Some(parent) => current = parent,
            None => return (Vec::new(), None),
        }
    }
}

/// A role as the library shows it and as a bot that wears it is told.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RoleDef {
    pub name: String,
    pub label: String,
    /// The working method (text set on the bot of the role folder).
    pub method: String,
    pub mode: Option<Mode>,
    pub harness: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub tool_ceiling: Option<Vec<String>>,
    pub skills: Vec<Skill>,
    pub laws: usize,
    pub truths: usize,
}

/// What a folder wears, resolved.
#[derive(Clone, Debug, Serialize)]
pub struct Roles {
    /// The folder that set the roles (the asked folder or an ancestor), if any.
    pub from: Option<String>,
    pub defs: Vec<RoleDef>,
    /// Laws and truths of the roles, for [`laws::effective_with`].
    #[serde(skip)]
    pub items: Vec<RoleItems>,
    pub notices: Vec<Notice>,
    /// The tools the roles allow at most (the intersection of their ceilings); `None` when no
    /// role sets one.
    pub tool_ceiling: Option<Vec<String>>,
    /// The mode the roles impose: the strictest of the modes they set (plan, then exec, then hybrid).
    pub mode: Option<Mode>,
}

impl Roles {
    pub fn names(&self) -> Vec<String> {
        self.defs.iter().map(|d| d.name.clone()).collect()
    }

    pub fn skill(&self, name: &str) -> Option<(&RoleDef, &Skill)> {
        self.defs.iter().find_map(|def| def.skills.iter().find(|s| s.name.eq_ignore_ascii_case(name.trim())).map(|s| (def, s)))
    }
}

/// Order of strictness of the modes: a plan bot never executes, an exec bot never plans.
fn strictness(mode: Mode) -> u8 {
    match mode {
        Mode::Plan => 2,
        Mode::Exec => 1,
        Mode::Hybrid => 0,
    }
}

/// The tools that remain when a grant meets a ceiling: the intersection. A folder can narrow
/// what its roles allow, never widen it.
pub fn apply_ceiling(granted: &[String], ceiling: &[String]) -> Vec<String> {
    granted.iter().filter(|tool| ceiling.contains(tool)).cloned().collect()
}

fn intersect(lists: impl Iterator<Item = Vec<String>>) -> Option<Vec<String>> {
    lists.fold(None, |acc: Option<Vec<String>>, next| match acc {
        None => Some(next),
        Some(previous) => Some(apply_ceiling(&previous, &next)),
    })
}

/// Resolves the roles of `space`. `instructions` holds the text set on each bot (the method of a
/// role is the text of its folder's bot).
pub fn resolve(
    state: &State,
    account: &str,
    tree: &Tree,
    settings: &BTreeMap<String, SettingsRow>,
    instructions: &BTreeMap<String, String>,
    space: &str,
) -> Roles {
    let (names, from) = worn_names(&tree.parents, settings, space);
    let known: BTreeSet<String> = role_spaces(tree).into_iter().collect();
    let mut notices = Vec::new();
    let mut defs: Vec<RoleDef> = Vec::new();
    let mut items = Vec::new();
    for name in names {
        if defs.iter().any(|d| d.name == name) {
            continue;
        }
        if !known.contains(&name) {
            notices.push(Notice {
                code: "role_missing",
                space: space.to_string(),
                item: None,
                message: format!("The role `{name}` is worn here but no such role exists: it is ignored."),
            });
            continue;
        }
        let row = settings.get(&name);
        let held = laws::own(state, account, &name);
        defs.push(RoleDef {
            label: state
                .spaces
                .get(&(account.to_string(), name.clone()))
                .and_then(|info| info.label.clone())
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| name.clone()),
            method: instructions.get(&name).cloned().unwrap_or_default().trim().to_string(),
            mode: row.and_then(|r| r.mode.as_deref()).and_then(Mode::parse),
            harness: row.and_then(|r| r.provider.clone()).filter(|p| p != "demo"),
            model: row.and_then(|r| r.model.clone()),
            effort: row.and_then(|r| r.effort.clone()),
            tool_ceiling: row.and_then(|r| r.tool_ceiling.clone()),
            skills: laws::skills_of(state, account, &name),
            laws: held.items.iter().filter(|i| i.kind == laws::ItemKind::Law).count(),
            truths: held.items.iter().filter(|i| i.kind == laws::ItemKind::Truth).count(),
            name: name.clone(),
        });
        items.push(RoleItems { role: name, items: held.items });
    }
    // Contradictions the resolver can see without reading prose: the modes and the skills.
    let modes: BTreeSet<&str> = defs.iter().filter_map(|d| d.mode).map(Mode::as_str).collect();
    let mode = defs.iter().filter_map(|d| d.mode).max_by_key(|m| strictness(*m));
    if modes.len() > 1 {
        notices.push(Notice {
            code: "role_conflict",
            space: space.to_string(),
            item: None,
            message: format!(
                "The roles disagree on the mode ({}): the strictest, {}, applies.",
                modes.iter().copied().collect::<Vec<_>>().join(", "),
                mode.map_or("none", Mode::as_str)
            ),
        });
    }
    let mut seen_skill: BTreeMap<String, String> = BTreeMap::new();
    for def in &defs {
        for skill in &def.skills {
            if let Some(other) = seen_skill.insert(skill.name.to_lowercase(), def.name.clone()) {
                notices.push(Notice {
                    code: "role_conflict",
                    space: def.name.clone(),
                    item: Some(skill.id.clone()),
                    message: format!("The skill `{}` exists in the roles {other} and {}: the first one is used.", skill.name, def.name),
                });
            }
        }
    }
    let tool_ceiling = intersect(defs.iter().filter_map(|d| d.tool_ceiling.clone()));
    Roles { from, defs, items, notices, tool_ceiling, mode }
}

fn clip(text: &str, max: usize) -> String {
    let flat = text.trim();
    if flat.chars().count() <= max {
        flat.to_string()
    } else {
        let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

/// The roles section of the instructions (empty when the folder wears none), within
/// [`ROLES_BUDGET`]: the skills that do not fit are left out and counted.
pub fn render(roles: &Roles, budget: usize) -> String {
    use crate::prompt_text as t;
    if roles.defs.is_empty() {
        return String::new();
    }
    let mut out = format!("## {}\n{}\n", t::ROLES_TITLE, t::roles_worn(&roles.names()));
    let mut omitted = 0;
    for def in &roles.defs {
        let head = if def.label != def.name { format!("{} ({})", def.name, def.label) } else { def.name.clone() };
        out.push_str(&format!("### {head}\n"));
        if !def.method.is_empty() {
            out.push_str(&format!("{} {}\n", t::METHOD, clip(&def.method, METHOD_CHARS)));
        }
        if let Some(ceiling) = &def.tool_ceiling {
            out.push_str(&format!("{} {}\n", t::CEILING, ceiling.join(", ")));
        }
        if !def.skills.is_empty() {
            out.push_str(&format!("{}\n", t::SKILLS_INTRO));
            for skill in &def.skills {
                let line = format!("- {} — {}\n", skill.name, skill.description);
                if tokens(&out) + tokens(&line) + 20 > budget {
                    omitted += 1;
                } else {
                    out.push_str(&line);
                }
            }
        }
    }
    if omitted > 0 {
        out.push_str(&format!("{}\n", t::skills_omitted(omitted)));
    }
    for notice in roles.notices.iter().filter(|n| n.code == "role_conflict" || n.code == "role_missing") {
        out.push_str(&format!("{} {}\n", t::CONTRADICTION, notice.message));
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests;
