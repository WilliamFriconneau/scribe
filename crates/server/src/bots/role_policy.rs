// SPDX-License-Identifier: AGPL-3.0-only
//! The tool policy of a bot, from its mode and the tool ceiling of its roles
//! (docs/bots-organisation.md, docs/bots-roles.md).
//!
//! - A **plan** bot may read, work its tickets, propose laws and write its memory inside its
//!   folder and direct parent; it never gets a shell, a file write, the repository, a browser or
//!   a tool that acts outside the memory. This is enforced twice, by
//!   the server and not by the prompt: the allow-list handed to the harness ([`tools_for`]) and a
//!   check on every tool call the harness reports ([`check_call`]), which refuses and stops the
//!   turn.
//! - An **exec** or **hybrid** bot gets the tools granted on its provider row.
//! - Whatever the mode, the **ceiling** of the roles worn is an upper bound: the grant is
//!   intersected with it. A folder can narrow, never widen.

use arcula_core::org::Mode;
use arcula_core::roles::apply_ceiling;

use super::perimeter::Denial;

/// Built-in read-only tools of each harness kind.
pub fn read_only_builtins(kind: &str) -> &'static [&'static str] {
    match kind {
        "pi" => &["read", "grep", "find", "ls"],
        "claude" => &["Read", "Glob", "Grep"],
        _ => &[],
    }
}

/// The built-in tool a rule names: `Bash(git *)` is the tool `Bash`.
fn builtin_of(rule: &str) -> &str {
    rule.split('(').next().unwrap_or(rule)
}

/// The tools of a turn, or `None` to leave the harness default.
///
/// `granted` is the allow-list of the provider row. With a plan mode or a ceiling the answer is
/// always an explicit list that is never wider than the read-only built-ins (plan) or the ceiling.
pub fn tools_for(kind: &str, mode: Mode, granted: Option<&[String]>, ceiling: Option<&[String]>) -> Option<Vec<String>> {
    let read_only: Vec<String> = read_only_builtins(kind).iter().map(|s| s.to_string()).collect();
    let mut tools: Option<Vec<String>> = match (mode, granted) {
        (Mode::Plan, Some(granted)) => Some(granted.iter().filter(|rule| read_only.iter().any(|r| r == builtin_of(rule))).cloned().collect()),
        (Mode::Plan, None) => Some(read_only.clone()),
        (_, Some(granted)) => Some(granted.to_vec()),
        (_, None) => None,
    };
    if let Some(ceiling) = ceiling {
        // Without an explicit grant the harness default is read only: never more than that.
        let base = tools.take().unwrap_or(read_only);
        tools = Some(base.into_iter().filter(|rule| apply_ceiling(&[builtin_of(rule).to_string()], ceiling).len() == 1 || apply_ceiling(std::slice::from_ref(rule), ceiling).len() == 1).collect());
    }
    tools
}

/// Names a plan bot may call, besides the read-only built-ins: its tickets, the skills and law
/// proposals, and the tools of the Scribe memory process, reads and writes included.
pub fn plan_may_call(name: &str) -> bool {
    let base = name.rsplit("__").next().unwrap_or(name);
    let bare = base.strip_prefix("cli_").unwrap_or(base);
    super::tickets::is_ticket_tool(bare)
        || matches!(bare, "skill_read" | "law_propose" | "laws" | "laws_and_truths")
        || name.starts_with("mcp__scribe__") && (super::stdio_memory::READ_TOOLS.contains(&bare) || super::stdio_memory::WRITE_TOOLS.contains(&bare))
        || ["read", "grep", "find", "ls", "Read", "Glob", "Grep"].contains(&name)
}

/// The server-side check of a tool call reported by the harness. An exec or hybrid bot is held
/// by the allow-list given to the harness; a plan bot is refused anything outside its set.
pub fn check_call(mode: Mode, name: &str) -> Result<(), Denial> {
    if mode == Mode::Plan && !plan_may_call(name) {
        return Err(Denial {
            code: "mode_refused",
            message: format!("A planning bot does not use `{}`: it reads, orders its tickets and asks others to act.", name.chars().take(60).collect::<String>()),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_plan_bot_gets_read_tools_only_whatever_the_row_grants() {
        let granted = strings(&["read", "bash", "write", "edit", "grep"]);
        assert_eq!(tools_for("pi", Mode::Plan, Some(&granted), None).unwrap(), strings(&["read", "grep"]));
        assert_eq!(tools_for("pi", Mode::Plan, None, None).unwrap(), strings(&["read", "grep", "find", "ls"]));
        let claude = strings(&["Read", "Bash(git *)", "Edit", "Grep"]);
        assert_eq!(tools_for("claude", Mode::Plan, Some(&claude), None).unwrap(), strings(&["Read", "Grep"]));
    }

    #[test]
    fn exec_and_hybrid_get_the_granted_tools_within_the_ceiling() {
        let granted = strings(&["read", "bash", "write"]);
        assert_eq!(tools_for("pi", Mode::Hybrid, Some(&granted), None).unwrap(), granted);
        assert_eq!(tools_for("pi", Mode::Exec, None, None), None);
        let ceiling = strings(&["read", "bash"]);
        assert_eq!(tools_for("pi", Mode::Exec, Some(&granted), Some(&ceiling)).unwrap(), strings(&["read", "bash"]));
        // A ceiling with no explicit grant never goes beyond the read-only default.
        let wide = strings(&["read", "bash", "write", "grep"]);
        assert_eq!(tools_for("pi", Mode::Exec, None, Some(&wide)).unwrap(), strings(&["read", "grep"]));
        // A rule is held by the ceiling through its built-in tool.
        let rules = strings(&["Bash(git *)", "Read"]);
        assert_eq!(tools_for("claude", Mode::Hybrid, Some(&rules), Some(&strings(&["Read"]))).unwrap(), strings(&["Read"]));
    }

    #[test]
    fn the_server_refuses_tools_outside_the_memory_of_a_plan_bot() {
        for name in ["bash", "write", "edit", "Bash", "Edit", "Write", "git", "browser_click", "mcp__mail__send"] {
            assert_eq!(check_call(Mode::Plan, name).unwrap_err().code, "mode_refused", "{name}");
            assert!(check_call(Mode::Exec, name).is_ok() && check_call(Mode::Hybrid, name).is_ok(), "{name}");
        }
        for name in ["read", "grep", "Read", "mcp__scribe__recall", "mcp__scribe__remember", "mcp__scribe__card_add", "mcp__scribe__ticket_create", "mcp__scribe__ticket_update", "ticket_comment", "mcp__scribe__skill_read", "cli_ticket_get"] {
            assert!(check_call(Mode::Plan, name).is_ok(), "{name}");
        }
    }
}
