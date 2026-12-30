// SPDX-License-Identifier: AGPL-3.0-only
//! The typed tools of the managers and of the Veilleur. Like the ticket tools, they are only
//! events: a provider emits the call, the server runs it for the bot of the folder, on the memory of
//! the account, inside the rules of the core, and reports the outcome.
//!
//! | Tool | Who | What |
//! |---|---|---|
//! | `goal_create`, `goal_list`, `goal_update`, `goal_cancel` | the Veilleur | goals, see [`super::goals`] |
//! | `bot_wake` | the Veilleur | wake the bot of a folder now |
//! | `budget_status`, `budget_set`, `budget_pause`, `budget_slow` | a plan bot, the Veilleur | the pools of the subtree |
//! | `worker_spawn`, `worker_list`, `worker_cancel` | a plan bot (a manager) | disposable workers |
//!
//! A disposable worker has none of them: it reports.

use arcula_core::bots::autonomy::budgets::{Author, Tree};
use arcula_core::bots::autonomy::modes::Mode;
use arcula_core::bots::autonomy::pacing::Period;
use arcula_core::bots::autonomy::workers::{NoRoles, SpawnContext, SpawnRequest, WorkerLimits};
use arcula_core::Store;
use serde::Deserialize;
use serde_json::{json, Value};

use super::goals;

/// Tools every provider may emit for the manager bots.
pub const TOOL_NAMES: [&str; 8] =
    ["budget_status", "budget_set", "budget_pause", "budget_slow", "worker_spawn", "worker_list", "worker_cancel", "bot_wake"];

/// Whether a tool name belongs to the autonomy tools (known or not).
pub fn is_tool(name: &str) -> bool {
    goals::is_goal_tool(name) || name.starts_with("budget_") || name.starts_with("worker_") || name == "bot_wake"
}

/// What a tool call needs to know: who calls, from which folder, in which mode.
pub struct ToolCtx<'a> {
    pub store: &'a Store,
    pub account: &'a str,
    /// The folder of the bot that calls.
    pub actor: &'a str,
    pub tree: Tree,
    pub mode: Mode,
    pub dispatcher: &'a str,
    /// Set when the caller is a disposable worker.
    pub worker: Option<i64>,
    pub limits: WorkerLimits,
    pub now: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusArgs {
    space: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetArgs {
    space: String,
    period: String,
    max_tokens: Option<u64>,
    max_cost: Option<f64>,
    soft_percent: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PauseArgs {
    space: String,
    paused: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SlowArgs {
    space: String,
    slow: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpawnArgs {
    space: String,
    task: String,
    ticket: Option<String>,
    max_tokens: Option<u64>,
    max_cost: Option<f64>,
    wall_seconds: i64,
    ttl_seconds: i64,
    tools: Option<Vec<String>>,
    roles: Option<Vec<String>>,
    harness: Option<String>,
    model: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelArgs {
    worker: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WakeArgs {
    space: String,
}

fn args<T: serde::de::DeserializeOwned>(input: &Value) -> Result<T, String> {
    let input = if input.is_null() { json!({}) } else { input.clone() };
    serde_json::from_value(input).map_err(|error| error.to_string())
}

/// The statement of the mode in the instructions of a bot, with the behaviour that goes with it.
pub fn mode_prompt(mode: Mode) -> &'static str {
    match mode {
        Mode::Plan => "Your mode is plan. You keep the todo up to date, order it, split large tickets, flag stale and duplicate ones, and help the person think. \
You never start the work: you have no shell, no file writes and no tools that write or send, and you take no execution ticket. Ask questions instead of guessing.",
        Mode::Exec => "Your mode is exec. You take the next feasible ticket and finish it with a state change and a short result comment. You do not reorder the whole todo.",
        Mode::Hybrid => "Your mode is hybrid. You may plan and you may execute: take the next feasible ticket and finish it with a state change and a short result comment; order your own todo when it helps.",
    }
}

/// The tools the folder of a bot is granted: the allow-list of its provider, else the read-only set.
pub fn grants_of(store: &Store, account: &str, space: &str) -> Vec<String> {
    let default = vec!["Read".to_string(), "Glob".to_string(), "Grep".to_string()];
    let Some(provider) = store.bot_settings_of(account).ok().and_then(|settings| settings.get(space).and_then(|row| row.provider.clone())) else {
        return default;
    };
    store
        .provider_get(account, &provider)
        .ok()
        .flatten()
        .and_then(|row| serde_json::from_str::<Value>(&row.options).ok())
        .and_then(|options| options.get("tools").and_then(Value::as_array).map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()))
        .unwrap_or(default)
}

/// The providers the account configured and enabled.
pub fn known_harnesses(store: &Store, account: &str) -> Vec<String> {
    store.providers_of(account).map(|rows| rows.into_iter().filter(|row| row.enabled).map(|row| row.id).collect()).unwrap_or_default()
}

fn micro(amount: f64) -> Result<u64, String> {
    goals::micro_of(amount)
}

/// The author of a budget change: the Veilleur, or the manager by its folder.
fn author(ctx: &ToolCtx<'_>) -> Author {
    if ctx.actor == ctx.dispatcher {
        Author::Veilleur
    } else {
        Author::Manager(ctx.actor.to_string())
    }
}

/// Runs one tool. `Err` is a message for the transcript.
pub fn run(ctx: &ToolCtx<'_>, name: &str, input: &Value) -> Result<Value, String> {
    if ctx.worker.is_some() {
        return Err("A disposable worker reports; it has no goal, budget or worker tools.".into());
    }
    let store = ctx.store;
    let dispatcher = ctx.actor == ctx.dispatcher;
    let account = ctx.account;
    let e = |error: arcula_core::Error| error.to_string();
    if goals::is_goal_tool(name) || name == "bot_wake" {
        if !dispatcher {
            return Err("The goal tools and bot_wake belong to the Veilleur, the dispatcher bot.".into());
        }
        if name == "bot_wake" {
            let a: WakeArgs = args(input)?;
            if !ctx.tree.contains_key(&a.space) {
                return Err("unknown folder".into());
            }
            store.autonomy_wake_folder(account, &a.space, ctx.now).map_err(e)?;
            return Ok(json!({ "woken": a.space }));
        }
        return goals::run(store, account, ctx.actor, name, input, ctx.now);
    }
    if name.starts_with("budget_") {
        if !dispatcher && ctx.mode != Mode::Plan {
            return Err("The budget tools belong to the plan bots (the managers) and the Veilleur.".into());
        }
        let who = author(ctx);
        return match name {
            "budget_status" => {
                let a: StatusArgs = args(input)?;
                let space = a.space.unwrap_or_else(|| ctx.actor.to_string());
                if !dispatcher && !arcula_core::bots::autonomy::budgets::subtree(&ctx.tree, ctx.actor).contains(&space) {
                    return Err("That folder is outside your subtree.".into());
                }
                store.autonomy_budget_tree(account, &ctx.tree, Some(&space), ctx.now).map_err(e)
            }
            "budget_set" => {
                let a: SetArgs = args(input)?;
                let period = Period::parse(&a.period).ok_or("the period is day or week")?;
                let cost = match a.max_cost {
                    Some(amount) => Some(micro(amount)?),
                    None => None,
                };
                store
                    .autonomy_budget_set(account, &ctx.tree, &who, &a.space, period, a.max_tokens, cost, a.soft_percent.unwrap_or(80), ctx.now)
                    .map_err(e)?;
                Ok(json!({ "space": a.space, "period": a.period, "max_tokens": a.max_tokens, "max_cost": a.max_cost }))
            }
            "budget_pause" => {
                let a: PauseArgs = args(input)?;
                store.autonomy_budget_flag(account, &ctx.tree, &who, &a.space, Some(a.paused), None, ctx.now).map_err(e)?;
                Ok(json!({ "space": a.space, "paused": a.paused }))
            }
            "budget_slow" => {
                let a: SlowArgs = args(input)?;
                store.autonomy_budget_flag(account, &ctx.tree, &who, &a.space, None, Some(a.slow), ctx.now).map_err(e)?;
                Ok(json!({ "space": a.space, "slow": a.slow }))
            }
            other => Err(format!("unknown budget tool `{other}`")),
        };
    }
    // worker_*
    if ctx.mode != Mode::Plan {
        return Err("Only a manager (a plan bot) has the worker tools.".into());
    }
    match name {
        "worker_spawn" => {
            let a: SpawnArgs = args(input)?;
            let request = SpawnRequest {
                creator: ctx.actor.to_string(),
                creator_worker: None,
                space: a.space.clone(),
                ticket: a.ticket,
                task: a.task,
                max_tokens: a.max_tokens,
                max_cost_micro: match a.max_cost {
                    Some(amount) => Some(micro(amount)?),
                    None => None,
                },
                wall_secs: a.wall_seconds,
                ttl_secs: a.ttl_seconds,
                tools: a.tools,
                harness: a.harness,
                model: a.model,
                roles: a.roles.unwrap_or_default(),
            };
            let worker = spawn(store, account, &request, Some(ctx.mode), &ctx.tree, ctx.limits, ctx.now).map_err(e)?;
            Ok(json!({ "worker": { "id": worker.id, "space": worker.space, "state": worker.state, "ttl_until": worker.ttl_until } }))
        }
        "worker_list" => {
            let workers = store.autonomy_workers(account, false).map_err(e)?;
            Ok(json!({ "workers": workers.iter().filter(|w| dispatcher || w.creator == ctx.actor).map(|w| json!({
                "id": w.id, "space": w.space, "state": w.state, "outcome": w.outcome, "ticket": w.ticket,
            })).collect::<Vec<_>>() }))
        }
        "worker_cancel" => {
            let a: CancelArgs = args(input)?;
            let worker = store.autonomy_worker(account, a.worker).map_err(e)?.ok_or("unknown worker")?;
            if !dispatcher && worker.creator != ctx.actor {
                return Err("That worker is not yours.".into());
            }
            Ok(json!({ "cancelled": store.autonomy_worker_cancel(account, a.worker, ctx.now).map_err(e)? }))
        }
        other => Err(format!("unknown tool `{other}` (known: {})", TOOL_NAMES.join(", "))),
    }
}

/// Creates a worker through the rules of the core, with what the server knows about the creator.
pub fn spawn(
    store: &Store,
    account: &str,
    request: &SpawnRequest,
    creator_mode: Option<Mode>,
    tree: &Tree,
    limits: WorkerLimits,
    now: i64,
) -> Result<arcula_core::bots::autonomy::workers::Worker, arcula_core::Error> {
    let owner = request.creator == "owner";
    let tools = if owner { Vec::new() } else { grants_of(store, account, &request.creator) };
    let bound = store
        .bot_settings_of(account)
        .ok()
        .and_then(|settings| settings.get(&request.space).and_then(|row| row.provider.clone().map(|provider| (provider, row.model.clone()))));
    let known = known_harnesses(store, account);
    let context = SpawnContext { tree, creator_mode, creator_tools: &tools, folder_harness: bound, known_harnesses: &known, limits, roles: &NoRoles };
    store.autonomy_worker_spawn(account, request, &context, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Tree {
        [("assistants", None), ("team", Some("assistants")), ("dev", Some("team"))].iter().map(|(a, b)| (a.to_string(), b.map(str::to_string))).collect()
    }

    fn ctx<'a>(store: &'a Store, actor: &'a str, mode: Mode, worker: Option<i64>) -> ToolCtx<'a> {
        ToolCtx { store, account: "a", actor, tree: tree(), mode, dispatcher: "assistants", worker, limits: WorkerLimits::default(), now: 1_000 }
    }

    #[test]
    fn the_tools_belong_to_their_bots() {
        let store = Store::in_memory().unwrap();
        let call = |actor: &str, mode, worker, name: &str, input: Value| run(&ctx(&store, actor, mode, worker), name, &input);
        // A worker has none of them.
        assert!(call("team", Mode::Plan, Some(1), "budget_status", json!({})).is_err());
        // Goals and wake: the Veilleur only.
        assert!(call("team", Mode::Plan, None, "goal_create", json!({ "text": "x" })).is_err());
        assert!(call("team", Mode::Plan, None, "bot_wake", json!({ "space": "dev" })).is_err());
        assert!(call("assistants", Mode::Plan, None, "bot_wake", json!({ "space": "dev" })).is_ok());
        assert!(call("assistants", Mode::Plan, None, "bot_wake", json!({ "space": "nowhere" })).is_err());
        // Budgets: plan bots and the Veilleur, not an exec bot.
        assert!(call("dev", Mode::Exec, None, "budget_status", json!({})).is_err());
        assert!(call("dev", Mode::Hybrid, None, "budget_status", json!({})).is_err());
        assert!(call("team", Mode::Plan, None, "budget_status", json!({})).is_ok());
        // A manager sees its own subtree only.
        assert!(call("team", Mode::Plan, None, "budget_status", json!({ "space": "assistants" })).is_err());
        assert!(call("assistants", Mode::Plan, None, "budget_status", json!({ "space": "dev" })).is_ok());
        // Workers: managers only.
        let spawn_input = json!({ "space": "dev", "task": "look", "max_tokens": 100, "wall_seconds": 60, "ttl_seconds": 600 });
        assert!(call("dev", Mode::Exec, None, "worker_spawn", spawn_input.clone()).is_err());
        assert!(call("team", Mode::Plan, None, "worker_spawn", json!({ "space": "dev" })).is_err(), "unknown or missing fields");
        assert!(call("team", Mode::Plan, None, "worker_spawn", json!({ "space": "dev", "task": "x", "state": "done", "wall_seconds": 1, "ttl_seconds": 1 })).is_err());
        assert!(call("nobody", Mode::Plan, None, "worker_launch", json!({})).is_err());
    }

    #[test]
    fn a_manager_sets_and_moves_allocations_inside_its_pool() {
        let store = Store::in_memory().unwrap();
        let owner = Author::Owner("a".into());
        store.autonomy_budget_set("a", &tree(), &owner, "team", Period::Day, Some(1000), None, 80, 1).unwrap();
        let call = |name: &str, input: Value| run(&ctx(&store, "team", Mode::Plan, None), name, &input);
        assert!(call("budget_set", json!({ "space": "dev", "period": "day", "max_tokens": 1500 })).is_err(), "above the pool of the manager");
        assert!(call("budget_set", json!({ "space": "dev", "period": "day", "max_tokens": 600 })).is_ok());
        let status = call("budget_status", json!({})).unwrap();
        assert_eq!(status["pools"]["day"]["allocated_tokens"], 600);
        assert!(call("budget_pause", json!({ "space": "dev", "paused": true })).is_ok());
        assert!(call("budget_slow", json!({ "space": "team", "slow": true })).is_err(), "not a child of its own");
        assert!(store.autonomy_flags("a", "dev").unwrap().0);
    }
}
