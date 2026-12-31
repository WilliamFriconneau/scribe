// SPDX-License-Identifier: AGPL-3.0-only
//! Server-enforced perimeter of a bot (#207).
//!
//! A folder bot reads and writes its own subtree (its space and the spaces below
//! it) and its direct parent folder; siblings, grandparents and unrelated
//! folders are refused. The only way to reach another part of the tree is to
//! delegate: a question goes up to an ancestor or down to a descendant, never
//! sideways, and a target that is neither is reached through the lowest common
//! ancestor (the caller journals that).
//!
//! Deny by default: an unknown space, a retired one and a space with no common
//! ancestor are all refused. Spaces are matched by their exact name, so a
//! renamed or look-alike path never matches.
//!
//! The check works on the tree of the signed-in account only, so a space of
//! another account does not exist here.

use std::collections::{BTreeMap, BTreeSet};

use super::provider::Event;

/// Why an operation was refused. `code` is stable, `message` is for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Denial {
    pub code: &'static str,
    pub message: String,
}

impl Denial {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Denial { code, message: message.into() }
    }
}

/// How a delegation travels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// The target is below the caller.
    Down,
    /// The target is above the caller.
    Up,
    /// The target is elsewhere: the question goes up to this ancestor, then down.
    ViaAncestor(String),
}

/// The spaces of one account and their parents.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    parent: BTreeMap<String, Option<String>>,
}

impl Tree {
    /// Build from `space -> parent`. A parent that is not in the map (retired or
    /// unknown) is dropped, so the child becomes a root; a self parent too.
    pub fn new(spaces: &BTreeMap<String, Option<String>>) -> Self {
        let parent = spaces
            .iter()
            .map(|(name, parent)| {
                let parent = parent.clone().filter(|p| p != name && spaces.contains_key(p));
                (name.clone(), parent)
            })
            .collect();
        Tree { parent }
    }

    /// Every space of the account, by name.
    pub fn spaces(&self) -> impl Iterator<Item = &String> {
        self.parent.keys()
    }

    pub fn contains(&self, space: &str) -> bool {
        self.parent.contains_key(space)
    }

    pub fn parent_of(&self, space: &str) -> Option<&str> {
        self.parent.get(space).and_then(|p| p.as_deref())
    }

    /// Ancestors of a space, nearest first. A loop in the parent links ends the walk.
    pub fn ancestors(&self, space: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut seen = BTreeSet::from([space.to_string()]);
        let mut current = space;
        while let Some(parent) = self.parent_of(current) {
            if !seen.insert(parent.to_string()) {
                break;
            }
            found.push(parent.to_string());
            current = parent;
        }
        found
    }

    /// Spaces without a parent.
    pub fn roots(&self) -> Vec<String> {
        self.parent.iter().filter(|(_, parent)| parent.is_none()).map(|(name, _)| name.clone()).collect()
    }

    pub fn children_of(&self, space: &str) -> Vec<String> {
        self.parent
            .iter()
            .filter(|(name, parent)| parent.as_deref() == Some(space) && name.as_str() != space)
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Whether `space` is `root` itself or below it.
    pub fn in_subtree(&self, root: &str, space: &str) -> bool {
        self.contains(root) && self.contains(space) && (root == space || self.ancestors(space).iter().any(|a| a == root))
    }

    /// Central authorization: may the bot of `actor` read `target`?
    /// Reading stays in the subtree of the bot.
    pub fn authorize(&self, actor: &str, target: &str) -> Result<(), Denial> {
        if !self.contains(actor) {
            return Err(Denial::new("unknown_space", "The acting space does not exist."));
        }
        if !self.contains(target) {
            return Err(Denial::new("unknown_space", format!("Unknown space `{target}`.")));
        }
        if self.in_subtree(actor, target) {
            Ok(())
        } else {
            Err(Denial::new("outside_perimeter", format!("`{target}` is outside the perimeter of `{actor}`.")))
        }
    }

    /// Authorization for a folder bot's memory and events: its subtree plus its
    /// direct parent folder. Siblings, grandparents and unrelated folders stay refused.
    pub fn authorize_folder_bot(&self, actor: &str, target: &str) -> Result<(), Denial> {
        if !self.contains(actor) {
            return Err(Denial::new("unknown_space", "The acting space does not exist."));
        }
        if !self.contains(target) {
            return Err(Denial::new("unknown_space", format!("Unknown space `{target}`.")));
        }
        if self.in_subtree(actor, target) || self.parent_of(actor) == Some(target) {
            Ok(())
        } else {
            Err(Denial::new("outside_perimeter", format!("`{target}` is outside the perimeter of `{actor}`.")))
        }
    }

    /// How a question from `from` reaches `to`.
    pub fn route(&self, from: &str, to: &str) -> Result<Route, Denial> {
        if !self.contains(from) {
            return Err(Denial::new("unknown_space", "The asking space does not exist."));
        }
        if !self.contains(to) {
            return Err(Denial::new("unknown_space", format!("Unknown space `{to}`.")));
        }
        if from == to {
            return Err(Denial::new("self", "A bot cannot delegate to itself."));
        }
        if self.in_subtree(from, to) {
            return Ok(Route::Down);
        }
        let up = self.ancestors(from);
        if up.iter().any(|a| a == to) {
            return Ok(Route::Up);
        }
        let target_line: BTreeSet<String> = self.ancestors(to).into_iter().collect();
        match up.into_iter().find(|a| target_line.contains(a)) {
            Some(common) => Ok(Route::ViaAncestor(common)),
            None => Err(Denial::new(
                "no_common_ancestor",
                format!("`{to}` cannot be reached from `{from}`: no common ancestor."),
            )),
        }
    }

    /// Check one provider event against the perimeter of `actor`. Every event
    /// of a turn goes through here before it is forwarded or stored.
    ///
    /// - a delegation (`space` of a nested agent) must be routable;
    /// - a space named by a tool call or a widget must be inside the perimeter;
    /// - events that carry no data scope pass.
    pub fn check_event(&self, actor: &str, event: &Event) -> Result<(), Denial> {
        self.check_event_with(actor, event, true)
    }

    fn check_event_with(&self, actor: &str, event: &Event, folder_bot: bool) -> Result<(), Denial> {
        match event {
            Event::NestedAgentStart { space: Some(space), .. } => self.route(actor, space).map(|_| ()),
            Event::ToolCall { input, .. } => self.check_value_spaces(actor, input, folder_bot),
            Event::Widget { props, .. } => self.check_value_spaces(actor, props, true),
            _ => Ok(()),
        }
    }

    /// A `space` field anywhere in a JSON value (to a small depth) names data.
    fn check_value_spaces(&self, actor: &str, value: &serde_json::Value, folder_bot: bool) -> Result<(), Denial> {
        fn walk(tree: &Tree, actor: &str, value: &serde_json::Value, depth: usize, folder_bot: bool) -> Result<(), Denial> {
            if depth > 6 {
                return Ok(());
            }
            match value {
                serde_json::Value::Object(map) => {
                    for (key, item) in map {
                        if key == "space" {
                            if let Some(name) = item.as_str() {
                                if folder_bot {
                                    tree.authorize_folder_bot(actor, name)?;
                                } else {
                                    tree.authorize(actor, name)?;
                                }
                            }
                        }
                        walk(tree, actor, item, depth + 1, folder_bot)?;
                    }
                    Ok(())
                }
                serde_json::Value::Array(items) => {
                    items.iter().try_for_each(|item| walk(tree, actor, item, depth + 1, folder_bot))
                }
                _ => Ok(()),
            }
        }
        walk(self, actor, value, 0, folder_bot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// root > house > garden, root > projects, other (a second root) > far.
    fn tree() -> Tree {
        let mut spaces = BTreeMap::new();
        for (name, parent) in [
            ("root", None),
            ("house", Some("root")),
            ("garden", Some("house")),
            ("projects", Some("root")),
            ("other", None),
            ("far", Some("other")),
            ("orphan", Some("retired-parent")),
        ] {
            spaces.insert(name.to_string(), parent.map(str::to_string));
        }
        Tree::new(&spaces)
    }

    #[test]
    fn a_bot_reaches_its_own_subtree_only() {
        let tree = tree();
        assert!(tree.authorize("house", "house").is_ok());
        assert!(tree.authorize("house", "garden").is_ok());
        assert!(tree.authorize("root", "garden").is_ok());
        for target in ["root", "projects", "far", "orphan"] {
            let denied = tree.authorize("house", target).unwrap_err();
            assert_eq!(denied.code, "outside_perimeter", "{target}");
        }
        assert_eq!(tree.authorize("house", "Garden").unwrap_err().code, "unknown_space");
        assert_eq!(tree.authorize("ghost", "house").unwrap_err().code, "unknown_space");
    }

    #[test]
    fn a_folder_bot_reads_and_writes_its_subtree_and_direct_parent_only() {
        let tree = tree();
        for target in ["house", "garden", "root"] {
            assert!(tree.authorize_folder_bot("house", target).is_ok(), "{target}");
        }
        for target in ["projects", "far", "orphan", "nowhere"] {
            assert_eq!(tree.authorize_folder_bot("house", target).unwrap_err().code, if target == "nowhere" { "unknown_space" } else { "outside_perimeter" }, "{target}");
        }
        assert!(tree.authorize_folder_bot("root", "house").is_ok());
        assert!(tree.authorize_folder_bot("root", "root").is_ok());
        assert_eq!(tree.authorize_folder_bot("root", "other").unwrap_err().code, "outside_perimeter");
        assert_eq!(tree.authorize_folder_bot("ghost", "house").unwrap_err().code, "unknown_space");
    }

    #[test]
    fn routes_go_down_up_or_through_the_common_ancestor() {
        let tree = tree();
        assert_eq!(tree.route("root", "garden"), Ok(Route::Down));
        assert_eq!(tree.route("garden", "root"), Ok(Route::Up));
        assert_eq!(tree.route("garden", "projects"), Ok(Route::ViaAncestor("root".into())));
        assert_eq!(tree.route("garden", "far").unwrap_err().code, "no_common_ancestor");
        assert_eq!(tree.route("garden", "garden").unwrap_err().code, "self");
        assert_eq!(tree.route("garden", "nowhere").unwrap_err().code, "unknown_space");
        // A space whose parent is gone is a root of its own.
        assert_eq!(tree.route("orphan", "root").unwrap_err().code, "no_common_ancestor");
    }

    #[test]
    fn a_loop_in_the_parent_links_ends() {
        let mut spaces = BTreeMap::new();
        spaces.insert("a".to_string(), Some("b".to_string()));
        spaces.insert("b".to_string(), Some("a".to_string()));
        let tree = Tree::new(&spaces);
        assert_eq!(tree.ancestors("a"), vec!["b".to_string()]);
        assert!(tree.route("a", "b").is_ok());
    }

    #[test]
    fn events_are_checked_for_the_spaces_they_name() {
        let tree = tree();
        let widget = |space: &str| Event::Widget {
            id: "w".into(),
            kind: "note".into(),
            props: json!({ "title": "t", "space": space }),
            expires: None,
        };
        assert!(tree.check_event("house", &widget("garden")).is_ok());
        assert!(tree.check_event("house", &widget("root")).is_ok(), "direct parent");
        assert_eq!(tree.check_event("house", &widget("projects")).unwrap_err().code, "outside_perimeter");
        let call = |input| Event::ToolCall { id: "t".into(), name: "read".into(), input };
        assert!(tree.check_event("house", &call(json!({"query": "x"}))).is_ok());
        assert!(tree.check_event("house", &call(json!({"nested": {"space": "root"}}))).is_ok(), "direct parent");
        assert!(tree.check_event("house", &call(json!({"nested": {"space": "projects"}}))).is_err());
        assert!(tree.check_event("house", &call(json!({"nested": {"space": "far"}}))).is_err());
        let nested = |space: Option<&str>| Event::NestedAgentStart {
            id: "n".into(),
            label: "l".into(),
            space: space.map(str::to_string),
            provider: None,
        };
        assert!(tree.check_event("house", &nested(Some("garden"))).is_ok());
        assert!(tree.check_event("house", &nested(Some("projects"))).is_ok(), "through the common ancestor");
        assert!(tree.check_event("house", &nested(Some("far"))).is_err());
        assert!(tree.check_event("house", &nested(None)).is_ok());
        assert!(tree.check_event("house", &Event::Delta { text: "x".into() }).is_ok());
    }
}
