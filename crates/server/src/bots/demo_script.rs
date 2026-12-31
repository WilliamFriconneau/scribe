// SPDX-License-Identifier: AGPL-3.0-only
//! Server-side demo script (#213, #241).
//!
//! The demo provider answers from fixtures chosen by a trigger word. This script
//! sits in front of it: it reads the text of the person and decides what the
//! demo bot does, so that the quick choices and the keywords of the front-end
//! reach every kind of widget and every route of the delegation engine. It
//! holds no replies of its own: text and widgets come from the fixtures in
//! `chat_fixtures.json` (and the built-in set), delegation from the engine.
//!
//! Keywords are English words, matched as whole words, case-insensitive:
//!
//! | Words | What happens |
//! |---|---|
//! | `choices`, `options`, `quick` | choices widget |
//! | `approval`, `approve`, `tool` | approval widget (`tools` runs the tool fixture) |
//! | `ticket`, `tickets` | ticket card |
//! | `table` | table |
//! | `chart`, `graph`, `bars` | bar chart; `line`, `trend` a line chart |
//! | `form` | form |
//! | `note`, `notes` | note card |
//! | `task`, `tasks`, `todo`, `progress` | task list |
//! | `code`, `diff`, `patch` | code block |
//! | `file`, `attachment` | attachment card |
//! | `demo`, `catalogue`, `everything`, `widgets` | every widget |
//! | `delegate`, `ask`, `nested`, `agent` | delegate to a descendant (named, else the first child); `chain` or `deep` goes on down |
//! | `escalate`, `parent`, `master` | ask the parent |
//! | `sibling`, `other`, `another` | ask a space outside the subtree, through the common ancestor |
//! | `slow`, `error`, `tools` | the built-in fixtures of the same name |
//! | `mcp`, `mcp <server> <tool> {json}` | list, or call, a tool of an MCP server granted to the branch (#265) |
//!
//! Several widget words give several widgets in one turn. Anything else gets the
//! default fixture, which lists what to try.

use std::sync::Arc;

use super::perimeter::Tree;
use super::provider::demo::{DemoProvider, Fixture, BUILTIN_FIXTURES};

/// Fixtures of the chat demo (the default one replaces the built-in default).
const CHAT_FIXTURES: &str = include_str!("chat_fixtures.json");

/// Fixtures that do the tickets of the autonomy worker (`$ticket` and `$version` are bound by
/// the provider from the task text). They come first: a word in a title must not pick another one.
const AUTONOMY_FIXTURES: &str = include_str!("autonomy_fixtures.json");

/// The question every delegated bot of the demo receives. A delegation passes a
/// question, never the context of the asking bot.
pub const QUESTION: &str = "answer-brief";
/// The question that asks the receiving bot to delegate onwards.
pub const CHAIN_QUESTION: &str = "chain-brief";

/// The demo provider with the fixtures of the chat.
pub fn provider() -> DemoProvider {
    let mut fixtures: Vec<Fixture> = serde_json::from_str(BUILTIN_FIXTURES).expect("built-in fixtures");
    fixtures.retain(|fixture| fixture.name != "default");
    let chat: Vec<Fixture> = serde_json::from_str(CHAT_FIXTURES).expect("chat fixtures");
    fixtures.extend(chat);
    let autonomy: Vec<Fixture> = serde_json::from_str(AUTONOMY_FIXTURES).expect("autonomy fixtures");
    fixtures.splice(0..0, autonomy);
    DemoProvider::new(fixtures).expect("the chat fixtures are valid streams")
}

/// What the demo bot of a space does with a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Ask the provider, one prompt after the other, in one turn.
    Prompts(Vec<String>),
    /// Hand a question to another space through the delegation engine.
    Delegate { target: String, question: String },
    /// Call a tool of a granted MCP server (`mcp <server> <tool> {json}`, #265). The arguments are
    /// the JSON that followed, or the reason it could not be read.
    Mcp { server: String, tool: String, args: Result<serde_json::Value, String> },
    /// List the MCP tools granted to the branch (`mcp`).
    McpHelp,
    /// File the request in the todo of the folder: a folder without a model on a real instance.
    File(String),
}

/// `mcp`, `mcp <server> <tool>` and `mcp <server> <tool> {json}`: the first word decides.
fn mcp_plan(text: &str) -> Option<Plan> {
    let mut parts = text.trim().splitn(4, char::is_whitespace).map(str::trim).filter(|part| !part.is_empty());
    if !parts.next()?.eq_ignore_ascii_case("mcp") {
        return None;
    }
    let (Some(server), Some(tool)) = (parts.next(), parts.next()) else { return Some(Plan::McpHelp) };
    let rest = text.trim().splitn(4, char::is_whitespace).nth(3).unwrap_or("").trim();
    let args = if rest.is_empty() {
        Ok(serde_json::json!({}))
    } else {
        serde_json::from_str(rest).map_err(|_| "The arguments are not valid JSON.".to_string())
    };
    Some(Plan::Mcp { server: server.to_string(), tool: tool.to_string(), args })
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn has(words: &[String], any: &[&str]) -> bool {
    any.iter().any(|candidate| words.iter().any(|word| word == candidate))
}

/// Widget keywords in a stable order: `(fixture trigger, keywords)`.
const KINDS: &[(&str, &[&str])] = &[
    ("show-choices", &["choices", "choice", "options", "quick"]),
    ("show-approval", &["approval", "approve", "approving", "tool"]),
    ("show-ticket", &["ticket", "tickets"]),
    ("show-table", &["table", "tables"]),
    ("show-bar", &["chart", "charts", "graph", "bars", "histogram"]),
    ("show-line", &["line", "trend"]),
    ("show-form", &["form", "forms"]),
    ("show-note", &["note", "notes"]),
    ("show-tasks", &["task", "tasks", "todo", "progress"]),
    ("show-code", &["code", "diff", "patch"]),
    ("show-attachment", &["file", "files", "attachment"]),
];

/// Decide what the bot of `actor` does with `text`.
///
/// `labels` maps a space to its label, so that a person can name a space by
/// either; only spaces of `tree` are ever chosen.
pub fn plan(text: &str, actor: &str, tree: &Tree, label_of: &dyn Fn(&str) -> String) -> Plan {
    if let Some(plan) = mcp_plan(text) {
        return plan;
    }
    let found = words(text);
    // A delegated bot answers its question and does not reply to the content.
    if text == QUESTION {
        return Plan::Prompts(vec![QUESTION.into()]);
    }
    if text == CHAIN_QUESTION {
        return match tree.children_of(actor).into_iter().next() {
            Some(child) => Plan::Delegate { target: child, question: CHAIN_QUESTION.into() },
            None => Plan::Prompts(vec![QUESTION.into()]),
        };
    }
    let named = |spaces: Vec<String>| {
        spaces.into_iter().find(|space| {
            let hit = |parts: Vec<String>| !parts.is_empty() && contains_run(&found, &parts);
            hit(words(&label_of(space))) || hit(words(space))
        })
    };
    let chain = has(&found, &["chain", "deep", "deeper"]);
    let question = if chain { CHAIN_QUESTION } else { QUESTION };

    if has(&found, &["escalate", "parent", "master"]) {
        if let Some(parent) = tree.parent_of(actor) {
            return Plan::Delegate { target: parent.to_string(), question: QUESTION.into() };
        }
    }
    if has(&found, &["sibling", "other", "another", "elsewhere"]) {
        let outside = tree
            .ancestors(actor)
            .into_iter()
            .flat_map(|ancestor| tree.children_of(&ancestor))
            .find(|space| space != actor && !tree.in_subtree(actor, space) && !tree.ancestors(actor).contains(space));
        if let Some(space) = outside {
            return Plan::Delegate { target: space, question: QUESTION.into() };
        }
    }
    if has(&found, &["delegate", "ask", "nested", "agent", "chain", "deep"]) {
        // A space named in the text wins, wherever it is; the engine decides if it may be reached.
        if let Some(space) = named(tree_spaces(tree)).filter(|space| space != actor) {
            return Plan::Delegate { target: space, question: question.into() };
        }
        if let Some(child) = tree.children_of(actor).into_iter().next() {
            return Plan::Delegate { target: child, question: question.into() };
        }
    }
    if has(&found, &["demo", "catalogue", "catalog", "everything", "widgets", "all"]) {
        return Plan::Prompts(vec!["show-all".into()]);
    }
    let mut prompts: Vec<String> = KINDS
        .iter()
        .filter(|(_, keywords)| has(&found, keywords))
        .map(|(trigger, _)| trigger.to_string())
        .collect();
    // `tools` and `tool` differ: the plural runs the tool fixture of the provider.
    if has(&found, &["tools"]) {
        prompts.retain(|p| p != "show-approval");
        prompts.insert(0, "tools".into());
    }
    for builtin in ["slow", "error"] {
        if has(&found, &[builtin]) {
            prompts.push(builtin.into());
        }
    }
    if prompts.is_empty() {
        prompts.push("default-reply".into());
    }
    Plan::Prompts(prompts)
}

fn contains_run(haystack: &[String], needle: &[String]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

fn tree_spaces(tree: &Tree) -> Vec<String> {
    let mut all = Vec::new();
    let mut stack: Vec<String> = tree.roots();
    while let Some(space) = stack.pop() {
        all.push(space.clone());
        stack.extend(tree.children_of(&space));
    }
    all.sort();
    all
}

/// Shared handle used by the hub.
pub fn shared_provider() -> Arc<DemoProvider> {
    Arc::new(provider())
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

    fn plan_for(text: &str, actor: &str) -> Plan {
        plan(text, actor, &tree(), &|space| space.to_string())
    }

    fn prompts(text: &str) -> Vec<String> {
        match plan_for(text, "garden") {
            Plan::Prompts(list) => list,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn keywords_and_chips_reach_every_kind_of_widget() {
        // The words of the quick choices of the choices widget.
        assert_eq!(prompts("show me a table"), ["show-table"]);
        assert_eq!(prompts("show me a chart"), ["show-bar"]);
        assert_eq!(prompts("Show me a FORM"), ["show-form"]);
        assert_eq!(prompts("show me everything"), ["show-all"]);
        for (text, want) in [
            ("quick choices", "show-choices"),
            ("approval please", "show-approval"),
            ("a ticket", "show-ticket"),
            ("a line trend", "show-line"),
            ("a note", "show-note"),
            ("my todo", "show-tasks"),
            ("a diff", "show-code"),
            ("an attachment", "show-attachment"),
        ] {
            assert_eq!(prompts(text), [want], "{text}");
        }
        assert_eq!(prompts("a table and a form"), ["show-table", "show-form"]);
        assert_eq!(prompts("hello there"), ["default-reply"]);
        assert_eq!(prompts("tools"), ["tools"]);
        assert_eq!(prompts("slow"), ["slow"]);
    }

    #[test]
    fn every_prompt_of_the_script_selects_a_fixture_that_is_not_the_default() {
        let demo = provider();
        for text in ["show-choices", "show-approval", "show-ticket", "show-table", "show-bar", "show-line", "show-form",
                     "show-note", "show-tasks", "show-code", "show-attachment", "show-all", "action-approved",
                     "action-denied", "action-form", QUESTION, "tools", "slow", "error"] {
            assert_ne!(demo.select(text).name, "default", "{text}");
        }
        assert_eq!(demo.select("default-reply").name, "default");
    }

    #[test]
    fn the_mcp_command_is_read_from_the_first_word() {
        assert_eq!(plan_for("mcp", "garden"), Plan::McpHelp);
        assert_eq!(plan_for("MCP fake", "garden"), Plan::McpHelp);
        assert_eq!(
            plan_for("mcp fake echo {\"text\": \"a b\"}", "garden"),
            Plan::Mcp { server: "fake".into(), tool: "echo".into(), args: Ok(serde_json::json!({ "text": "a b" })) }
        );
        assert_eq!(
            plan_for("mcp fake echo", "garden"),
            Plan::Mcp { server: "fake".into(), tool: "echo".into(), args: Ok(serde_json::json!({})) }
        );
        assert!(matches!(plan_for("mcp fake echo {oops", "garden"), Plan::Mcp { args: Err(_), .. }));
        // Only the first word: a sentence that mentions it is an ordinary message.
        assert_eq!(prompts("what is mcp"), ["default-reply"]);
    }

    #[test]
    fn delegation_words_pick_the_route() {
        assert_eq!(plan_for("delegate", "root"), Plan::Delegate { target: "house".into(), question: QUESTION.into() });
        assert_eq!(plan_for("ask garden", "root"), Plan::Delegate { target: "garden".into(), question: QUESTION.into() });
        assert_eq!(plan_for("delegate deep", "root"), Plan::Delegate { target: "house".into(), question: CHAIN_QUESTION.into() });
        assert_eq!(plan_for("escalate", "garden"), Plan::Delegate { target: "house".into(), question: QUESTION.into() });
        assert_eq!(plan_for("ask a sibling", "house"), Plan::Delegate { target: "projects".into(), question: QUESTION.into() });
        // The chain continues down, and ends at a leaf.
        assert_eq!(plan_for(CHAIN_QUESTION, "house"), Plan::Delegate { target: "garden".into(), question: CHAIN_QUESTION.into() });
        assert_eq!(plan_for(CHAIN_QUESTION, "garden"), Plan::Prompts(vec![QUESTION.into()]));
        // A leaf with nobody to ask just answers.
        assert_eq!(prompts("delegate"), ["default-reply"]);
    }
}
