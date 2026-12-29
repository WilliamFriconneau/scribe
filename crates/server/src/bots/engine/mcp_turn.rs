// SPDX-License-Identifier: AGPL-3.0-only
//! The turn of a bot that calls a tool of a granted MCP server (#265), for the demo provider.
//!
//! The call goes through the same events as any tool use (`tool_call`, `tool_result`), so the
//! chat shows it end to end. A read-only tool runs at once. A tool that writes or sends asks the
//! person first with the approval widget (#241) and runs only on `allow`, from the call that was
//! journaled when the widget was sent, not from what the widget says.
//!
//! What a server returns is data from a third party. The result frame says so (`external`), it
//! is cut to the size cap, and it is never read back by the demo script: the text the bot keeps
//! as its own answer (and hands to a bot that asked it) is a neutral sentence, not the output.

use serde_json::{json, Value};

use super::*;
use crate::bots::mcp::{grants as mcp_grants, run as mcp_run};

/// The answer of the person to an approval, once the pending call was found.
pub struct Resume {
    pub(super) allowed: bool,
    pub(super) journal_id: i64,
    pub(super) server_id: String,
    pub(super) tool: String,
    pub(super) args: String,
}

impl Engine {
    /// Take the pending call of an approval widget (once) and settle a refusal at once.
    pub(super) fn mcp_claim(&self, store: &arcula_core::Store, space: &str, widget: &str, action: &str) -> Option<Resume> {
        let (journal_id, server_id, tool, args) = store.mcp_call_claim(&self.account, space, widget).ok().flatten()?;
        let allowed = action == "allow";
        if !allowed {
            let _ = store.mcp_call_finish(&self.account, journal_id, "declined", "declined by the person", 0);
        }
        Some(Resume { allowed, journal_id, server_id, tool, args })
    }

    /// `mcp`: what is granted to the branch.
    pub(super) fn mcp_help(&mut self, actor: &str, scope: &Scope) -> Outcome {
        let mut out = Outcome::default();
        let Some(store) = self.store() else {
            self.say(scope, "[the memory is busy or locked] ");
            return out;
        };
        let granted = mcp_grants::granted_servers(&store, &self.account, &self.tree, actor);
        let text = if granted.is_empty() {
            "No MCP server is granted to this branch. Add one on the Connections page and grant it to a branch. ".to_string()
        } else {
            let list: Vec<String> = granted
                .iter()
                .map(|(server, tools)| {
                    let names: Vec<String> =
                        tools.iter().map(|t| format!("{} ({})", t.name, if t.read_only { "read" } else { "asks first" })).collect();
                    format!("{}: {}", server.name, names.join(", "))
                })
                .collect();
            format!("MCP tools granted to this branch: {}. Try: mcp <server> <tool> {{json arguments}}. ", list.join("; "))
        };
        out.push_text(&text);
        self.say(scope, &text);
        out
    }

    /// `mcp <server> <tool> {json}`.
    pub(super) async fn mcp_call(&mut self, actor: &str, scope: &Scope, server: &str, tool: &str, args: Result<Value, String>) -> Outcome {
        let mut out = Outcome::default();
        let args = match args {
            Ok(args) => args,
            Err(reason) => {
                self.say(scope, &format!("[refused: {reason}] "));
                return out;
            }
        };
        let Some(store) = self.store() else {
            self.say(scope, "[the memory is busy or locked] ");
            return out;
        };
        let prepared = mcp_run::prepare(&self.app, &store, &self.account, &self.tree, actor, server, tool, args);
        match prepared {
            mcp_run::Prepared::Refused(reason) => {
                if let Ok(servers) = store.mcp_servers_of(&self.account) {
                    if let Some(known) = servers.iter().find(|s| s.name.eq_ignore_ascii_case(server)) {
                        mcp_run::journal_refusal(&store, &self.account, actor, Some(scope.run), known, tool, &reason);
                    }
                }
                drop(store);
                self.audit(actor, Some(scope.run), "mcp_refused", &clip(&format!("{server}/{tool}"), 100), json!({}));
                self.say(scope, &format!("[refused: {}] ", clip(&reason, 240)));
            }
            mcp_run::Prepared::Run(call) => {
                drop(store);
                self.mcp_execute(actor, scope, call, None, &mut out).await;
            }
            mcp_run::Prepared::Approve(call) => {
                let wid = format!("mcp-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
                let global = format!("r{}-{wid}", scope.run);
                let stored = mcp_run::begin_pending(&store, &self.account, actor, Some(scope.run), &call, &global);
                drop(store);
                let props = json!({
                    "tool": clip(&format!("mcp:{}/{}", call.resolved.row.name, call.tool.name), 80),
                    "summary": clip(
                        &format!("Call `{}` on the MCP server `{}`. This tool can write or send: it runs only if you allow it.", call.tool.name, call.resolved.row.name),
                        240,
                    ),
                    "args": call.args,
                });
                if !stored || widget::validate("approval", &props).is_err() {
                    self.say(scope, "[the approval could not be prepared] ");
                    return out;
                }
                let mut frame = json!({
                    "type": "widget", "id": global, "kind": "approval", "props": props,
                    "expires": arcula_core::now() + 1800,
                });
                if let Some(agent) = &scope.agent {
                    frame["agent"] = json!(agent);
                }
                self.say(scope, "This tool can change things outside Scribe, so it asks first. ");
                self.emit(frame);
                // A widget is usable at once: it must be stored before the turn ends.
                let root = self.root_space_hint(scope);
                self.persist(&root);
                out.push_text("Waiting for your approval. ");
            }
        }
        out
    }

    /// Run a prepared call and show it as a tool use.
    async fn mcp_execute(&mut self, actor: &str, scope: &Scope, call: mcp_run::Call, existing: Option<i64>, out: &mut Outcome) {
        let id = format!("mcp-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let (server, tool) = (call.resolved.row.name.clone(), call.tool.name.clone());
        let input = if call.args.to_string().len() > MAX_TOOL_INPUT_BYTES { json!({ "truncated": true }) } else { call.args.clone() };
        let mut frame = json!({ "type": "tool_call", "id": id, "name": clip(&format!("mcp:{server}/{tool}"), 80), "input": input });
        if let Some(agent) = &scope.agent {
            frame["agent"] = json!(agent);
        }
        self.emit(frame);
        let outcome = mcp_run::execute(&self.app, &self.account, actor, Some(scope.run), call, existing).await;
        let mut result = mcp_run::result_frame(&id, &outcome, &tool, MAX_TOOL_RESULT_CHARS);
        if let Some(agent) = &scope.agent {
            result["agent"] = json!(agent);
        }
        self.emit(result);
        self.audit(
            actor,
            Some(scope.run),
            if outcome.is_error { "mcp_call_failed" } else { "mcp_call" },
            &clip(&format!("{server}/{tool}"), 100),
            json!({ "call": id, "millis": outcome.millis }),
        );
        // A neutral sentence: the output itself stays in the result frame, flagged as external.
        let note = if outcome.is_error {
            format!("`{tool}` on `{server}` returned an error. ")
        } else {
            format!("`{tool}` on `{server}` answered; its output is external data and is shown as such above. ")
        };
        out.push_text(&note);
        self.say(scope, &note);
    }

    /// The person answered an approval: run the journaled call, or note that it was declined.
    pub(super) async fn mcp_resume(&mut self, space: &str, resume: Resume, scope: &Scope) -> Outcome {
        let mut out = Outcome::default();
        if !resume.allowed {
            let note = format!("Declined: `{}` did not run. ", clip(&resume.tool, 60));
            out.push_text(&note);
            self.say(scope, &note);
            return out;
        }
        let args: Value = serde_json::from_str(&resume.args).unwrap_or(Value::Null);
        let Some(store) = self.store() else {
            self.say(scope, "[the memory is busy or locked] ");
            return out;
        };
        // The grant may have changed since the question was asked: check again.
        let name = store.mcp_server_get(&self.account, &resume.server_id).ok().flatten().map(|s| s.name);
        let prepared = match &name {
            Some(name) => mcp_run::prepare(&self.app, &store, &self.account, &self.tree, space, name, &resume.tool, args),
            None => mcp_run::Prepared::Refused("The server was removed.".into()),
        };
        match prepared {
            mcp_run::Prepared::Run(call) | mcp_run::Prepared::Approve(call) => {
                drop(store);
                self.mcp_execute(space, scope, call, Some(resume.journal_id), &mut out).await;
            }
            mcp_run::Prepared::Refused(reason) => {
                let _ = store.mcp_call_finish(&self.account, resume.journal_id, "refused", &reason, 0);
                drop(store);
                self.say(scope, &format!("[refused: {}] ", clip(&reason, 240)));
            }
        }
        out
    }
}
