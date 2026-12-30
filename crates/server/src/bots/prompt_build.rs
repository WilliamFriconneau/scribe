// SPDX-License-Identifier: AGPL-3.0-only
//! Builds the complete instructions of a bot from the live memory: the one place where the
//! tree, the settings of the bots, the permanent roles, the laws and the shared todo meet.
//! The chat and the preview of the Config tab both call [`build`], so what the person sees is
//! what the bot is told (docs/bots-organisation.md).

use std::collections::BTreeMap;

use arcula_core::bots::read::SettingsRow;
use arcula_core::laws::{self, Budget, Effective, Tree};
use arcula_core::org::{self, BotInfo, Mode, OrgCache, OrgInput};
use arcula_core::prompt::{self, Prompt, PromptInput};
use arcula_core::roles::{self, Roles};
use arcula_core::{State, Store};

use super::binding;
use super::perimeter::Tree as Perimeter;

pub struct Built {
    pub prompt: Prompt,
    pub effective: Effective,
    pub roles: Roles,
    pub mode: Mode,
}

/// What the organisation shows of each bot: explicit or role-derived mode, binding, roles.
pub fn bot_infos(tree: &Tree, settings: &BTreeMap<String, SettingsRow>) -> BTreeMap<String, BotInfo> {
    let perimeter = Perimeter::new(&tree.parents);
    let known: std::collections::BTreeSet<String> = roles::role_spaces(tree).into_iter().collect();
    let mut found = BTreeMap::new();
    for name in tree.parents.keys() {
        let (worn, _) = roles::worn_names(&tree.parents, settings, name);
        let worn: Vec<String> = worn.into_iter().filter(|r| known.contains(r)).collect();
        let explicit = settings.get(name).and_then(|row| row.mode.as_deref()).and_then(Mode::parse);
        // Without an explicit mode, the strictest mode of the roles worn applies, then the place in the tree.
        let from_roles = worn
            .iter()
            .filter_map(|r| settings.get(r).and_then(|row| row.mode.as_deref()).and_then(Mode::parse))
            .max_by_key(|m| match m {
                Mode::Plan => 2,
                Mode::Exec => 1,
                Mode::Hybrid => 0,
            });
        let bound = binding::resolve(&perimeter, settings, name);
        // A role gives the default harness, model and effort when nothing is bound above.
        let role_row = worn.iter().filter_map(|r| settings.get(r)).find(|row| row.provider.as_deref().is_some_and(|p| p != binding::DEMO));
        let (harness, model) = match (&bound, role_row) {
            (Some(b), _) => (Some(b.provider.clone()), b.model.clone()),
            (None, Some(row)) => (row.provider.clone(), row.model.clone()),
            (None, None) => (None, None),
        };
        found.insert(name.clone(), BotInfo { mode: explicit.or(from_roles), harness, model, roles: worn });
    }
    found
}

/// The effective mode of the bot of `space`.
pub fn mode_of(tree: &Tree, settings: &BTreeMap<String, SettingsRow>, space: &str) -> Mode {
    let bots = bot_infos(tree, settings);
    let labels = BTreeMap::new();
    org::effective_mode(&OrgInput { parents: &tree.parents, labels: &labels, bots: &bots, general: tree.general.as_deref() }, space)
}

/// Builds the instructions of the bot of `space`. `detail` is true for the bot that supervises
/// the others (the one of the general folder): it also sees their harness and model.
#[allow(clippy::too_many_arguments)]
pub fn build(
    store: Option<&Store>,
    state: &State,
    account: &str,
    general: &str,
    settings: &BTreeMap<String, SettingsRow>,
    instructions: &BTreeMap<String, String>,
    space: &str,
    now: i64,
) -> Built {
    let parents = super::api::visible(state, account);
    let tree = Tree::new(parents, Some(general).filter(|g| !g.is_empty()));
    let labels: BTreeMap<String, String> = tree.parents.keys().map(|n| (n.clone(), super::api::label_of(state, account, n))).collect();
    let roles = roles::resolve(state, account, &tree, settings, instructions, space);
    let effective = laws::effective_with(state, account, &tree, space, Budget::default(), &roles.items);
    let bots = bot_infos(&tree, settings);
    let mode = org::effective_mode(&OrgInput { parents: &tree.parents, labels: &labels, bots: &bots, general: tree.general.as_deref() }, space);
    let own = instructions.get(space).map(String::as_str);
    let prompt = prompt::assemble(
        &PromptInput {
            store,
            state,
            account,
            parents: &tree.parents,
            labels: &labels,
            bots: &bots,
            general: tree.general.as_deref(),
            viewer: space,
            detail: tree.general.as_deref() == Some(space),
            instructions: own,
            roles: &roles,
            now,
            cache: OrgCache::global(),
        },
        &effective,
    );
    Built { prompt, effective, roles, mode }
}
