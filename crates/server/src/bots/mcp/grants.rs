// SPDX-License-Identifier: AGPL-3.0-only
//! Grants of MCP servers to branches, with tighten-only inheritance (#218 semantics).
//!
//! A grant on a space applies to that space and to every space below it. A space further down
//! may carry its own grant of the same server, and that grant can only narrow: what a descendant
//! lists beyond what its ancestors allow is ignored at read time and refused at write time. A
//! space without any grant in its chain has no access, so a sibling branch of a granted branch
//! cannot call the server.

use arcula_core::bots::mcp::{effective_tools, GrantRow, ToolRow, CLIENT_BOTS};
use arcula_core::Store;

use crate::bots::perimeter::Tree;

/// The spaces from the root down to `space`.
pub fn chain(tree: &Tree, space: &str) -> Vec<String> {
    let mut up = tree.ancestors(space);
    up.reverse();
    up.push(space.to_string());
    up
}

/// Tools of a server that a space may use, or `None` when no grant reaches it.
pub fn effective_for(grants: &[GrantRow], tools: &[ToolRow], tree: &Tree, space: &str) -> Option<Vec<String>> {
    let spaces = chain(tree, space);
    let applying: Vec<&GrantRow> =
        spaces.iter().filter_map(|name| grants.iter().find(|grant| &grant.space == name)).collect();
    let enabled: Vec<String> = tools.iter().filter(|tool| tool.enabled).map(|tool| tool.name.clone()).collect();
    effective_tools(&applying, &enabled)
}

/// Why a grant cannot be written.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A tool the server does not have.
    UnknownTool(String),
    /// A tool that an ancestor does not allow: a child can never widen.
    Widening(String),
}

/// Check a grant of `tools` on `space` before it is stored. `None` means "everything the
/// ancestors allow", which is never a widening.
pub fn check_write(
    grants: &[GrantRow],
    tools: &[ToolRow],
    tree: &Tree,
    space: &str,
    wanted: &Option<Vec<String>>,
) -> Result<(), Refusal> {
    let Some(list) = wanted else { return Ok(()) };
    for tool in list {
        if !tools.iter().any(|known| &known.name == tool) {
            return Err(Refusal::UnknownTool(tool.clone()));
        }
    }
    // What the ancestors alone allow (the chain without the space itself).
    let mut above = tree.ancestors(space);
    above.reverse();
    let applying: Vec<&GrantRow> = above.iter().filter_map(|name| grants.iter().find(|grant| &grant.space == name)).collect();
    let all: Vec<String> = tools.iter().map(|tool| tool.name.clone()).collect();
    if let Some(allowed) = effective_tools_of_all(&applying, &all) {
        for tool in list {
            if !allowed.contains(tool) {
                return Err(Refusal::Widening(tool.clone()));
            }
        }
    }
    Ok(())
}

/// Like [`effective_tools`] but over every tool of the server, enabled or not: a tool that is
/// switched off now may be switched on later, and a grant may name it.
fn effective_tools_of_all(chain: &[&GrantRow], all: &[String]) -> Option<Vec<String>> {
    effective_tools(chain, all)
}

/// Every server a space may use, with its tools: `(server id, tools)`.
pub fn granted_servers(store: &Store, account: &str, tree: &Tree, space: &str) -> Vec<(arcula_core::bots::mcp::ServerRow, Vec<ToolRow>)> {
    let Ok(servers) = store.mcp_servers_of(account) else { return Vec::new() };
    let all = store.mcp_grants_of(account, None, CLIENT_BOTS).unwrap_or_default();
    let mut found = Vec::new();
    for server in servers.into_iter().filter(|server| server.enabled) {
        let grants: Vec<GrantRow> = all.iter().filter(|grant| grant.server_id == server.id).cloned().collect();
        let tools = store.mcp_tools_of(account, &server.id).unwrap_or_default();
        if let Some(allowed) = effective_for(&grants, &tools, tree, space) {
            let usable: Vec<ToolRow> = tools.into_iter().filter(|tool| allowed.contains(&tool.name)).collect();
            if !usable.is_empty() {
                found.push((server, usable));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// root > house > garden, root > projects.
    fn tree() -> Tree {
        let mut spaces = BTreeMap::new();
        for (name, parent) in [("root", None), ("house", Some("root")), ("garden", Some("house")), ("projects", Some("root"))] {
            spaces.insert(name.to_string(), parent.map(str::to_string));
        }
        Tree::new(&spaces)
    }

    fn tool(name: &str, enabled: bool) -> ToolRow {
        ToolRow { name: name.into(), description: String::new(), input_schema: "{}".into(), read_only: true, enabled }
    }

    fn grant(space: &str, tools: Option<&[&str]>) -> GrantRow {
        GrantRow {
            server_id: "s".into(),
            client: CLIENT_BOTS.into(),
            space: space.into(),
            tools: tools.map(|list| list.iter().map(|t| t.to_string()).collect()),
        }
    }

    fn names(found: Option<Vec<String>>) -> Option<Vec<&'static str>> {
        found.map(|list| list.into_iter().map(|t| &*Box::leak(t.into_boxed_str())).collect())
    }

    #[test]
    fn a_grant_reaches_the_branch_and_not_its_siblings() {
        let tools = [tool("a", true), tool("b", true)];
        let grants = [grant("house", None)];
        assert_eq!(names(effective_for(&grants, &tools, &tree(), "house")), Some(vec!["a", "b"]));
        assert_eq!(names(effective_for(&grants, &tools, &tree(), "garden")), Some(vec!["a", "b"]));
        assert_eq!(effective_for(&grants, &tools, &tree(), "projects"), None, "a sibling branch has no access");
        assert_eq!(effective_for(&grants, &tools, &tree(), "root"), None, "the parent is not widened either");
    }

    #[test]
    fn a_child_can_narrow_and_never_widen() {
        let tools = [tool("a", true), tool("b", true), tool("c", true)];
        let grants = [grant("house", Some(&["a", "b"])), grant("garden", Some(&["b", "c"]))];
        // `c` is listed by the child but not allowed above: ignored.
        assert_eq!(names(effective_for(&grants, &tools, &tree(), "garden")), Some(vec!["b"]));
        assert_eq!(names(effective_for(&grants, &tools, &tree(), "house")), Some(vec!["a", "b"]));
        // Narrowing to nothing is a way to say no.
        let none = [grant("house", None), grant("garden", Some(&[]))];
        assert_eq!(names(effective_for(&none, &tools, &tree(), "garden")), Some(vec![]));
    }

    #[test]
    fn a_tool_switched_off_is_in_no_grant() {
        let tools = [tool("a", true), tool("w", false)];
        let grants = [grant("house", Some(&["a", "w"]))];
        assert_eq!(names(effective_for(&grants, &tools, &tree(), "house")), Some(vec!["a"]));
    }

    #[test]
    fn writing_a_widening_grant_is_refused() {
        let tools = [tool("a", true), tool("b", true), tool("c", false)];
        let grants = [grant("house", Some(&["a"]))];
        let widening = check_write(&grants, &tools, &tree(), "garden", &Some(vec!["a".into(), "b".into()]));
        assert_eq!(widening, Err(Refusal::Widening("b".into())));
        assert_eq!(check_write(&grants, &tools, &tree(), "garden", &Some(vec!["a".into()])), Ok(()));
        assert_eq!(check_write(&grants, &tools, &tree(), "garden", &None), Ok(()));
        assert_eq!(check_write(&grants, &tools, &tree(), "garden", &Some(vec!["zzz".into()])), Err(Refusal::UnknownTool("zzz".into())));
        // With no grant above, a first grant is the administrator's choice.
        assert_eq!(check_write(&[], &tools, &tree(), "house", &Some(vec!["a".into(), "b".into()])), Ok(()));
    }
}
