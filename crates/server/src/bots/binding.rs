// SPDX-License-Identifier: AGPL-3.0-only
//! Which provider a space's bot runs on.
//!
//! A space is *bound* when its settings row names a real provider (a row of the registry
//! other than the built-in `demo`). The binding of a space is its own when it has one, else
//! the one of its nearest ancestor, else there is none and the demo provider answers.
//! The `demo` value that `scribe bots bootstrap` writes on every folder counts as "not
//! bound": it only records the default, it must not hide the binding of an ancestor.

use std::collections::BTreeMap;

use arcula_core::bots::read::SettingsRow;

use super::perimeter::Tree;

/// Name of the built-in provider that answers when nothing is bound.
pub const DEMO: &str = "demo";

/// The provider, model and effort a space runs on, and where they were set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The space whose settings row holds the binding (the space itself or an ancestor).
    pub from: String,
}

fn bound(row: &SettingsRow) -> Option<&str> {
    row.provider.as_deref().filter(|name| !name.is_empty() && *name != DEMO)
}

/// The binding of `space`: its own, else the nearest ancestor's, else none.
pub fn resolve(tree: &Tree, settings: &BTreeMap<String, SettingsRow>, space: &str) -> Option<Binding> {
    let mut chain = vec![space.to_string()];
    chain.extend(tree.ancestors(space));
    chain.into_iter().find_map(|name| {
        let row = settings.get(&name)?;
        let provider = bound(row)?.to_string();
        Some(Binding { provider, model: row.model.clone(), effort: row.effort.clone(), from: name })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(provider: Option<&str>, model: Option<&str>) -> SettingsRow {
        SettingsRow {
            provider: provider.map(str::to_string),
            model: model.map(str::to_string),
            effort: None,
            mode: None,
            roles: None,
            tool_ceiling: None,
            context_tokens: None,
            budget_tokens: None,
            updated_at: 0,
        }
    }

    fn tree() -> Tree {
        let spaces: BTreeMap<String, Option<String>> = [("root", None), ("house", Some("root")), ("garden", Some("house")), ("other", None)]
            .into_iter()
            .map(|(name, parent)| (name.to_string(), parent.map(str::to_string)))
            .collect();
        Tree::new(&spaces)
    }

    #[test]
    fn own_binding_then_nearest_ancestor_then_none() {
        let mut settings = BTreeMap::new();
        settings.insert("root".to_string(), row(Some("pi-go"), Some("m1")));
        settings.insert("house".to_string(), row(Some("claude-main"), None));
        let tree = tree();
        assert_eq!(resolve(&tree, &settings, "house").unwrap().provider, "claude-main");
        let garden = resolve(&tree, &settings, "garden").unwrap();
        assert_eq!((garden.provider.as_str(), garden.from.as_str()), ("claude-main", "house"));
        let root = resolve(&tree, &settings, "root").unwrap();
        assert_eq!((root.provider.as_str(), root.model.as_deref()), ("pi-go", Some("m1")));
        assert_eq!(resolve(&tree, &settings, "other"), None);
    }

    #[test]
    fn demo_and_unset_rows_do_not_hide_an_ancestor() {
        let mut settings = BTreeMap::new();
        settings.insert("root".to_string(), row(Some("pi-go"), None));
        settings.insert("house".to_string(), row(Some("demo"), None));
        settings.insert("garden".to_string(), row(None, None));
        let tree = tree();
        assert_eq!(resolve(&tree, &settings, "garden").unwrap().from, "root");
        assert_eq!(resolve(&tree, &settings, "house").unwrap().from, "root");
    }
}
