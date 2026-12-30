// SPDX-License-Identifier: AGPL-3.0-only
//! The Veilleur: the dispatcher bot the owner talks to in plain sentences.
//!
//! The Veilleur is the bot of the dispatcher folder, the top of the Assistants root (the general
//! folder, or `ARCULA_BOTS_DISPATCHER_SPACE`). It has four typed tools that no other bot has:
//! `goal_create`, `goal_list`, `goal_update` and `goal_cancel`. Like the ticket tools they are
//! only events: the server runs them, for the dispatcher, on the memory of the account. The
//! storage and the rules are in `arcula_core::bots::autonomy::goals`.

use arcula_core::bots::autonomy::goals::{Goal, GoalPatch};
use arcula_core::tickets::Actor;
use arcula_core::Store;
use serde::Deserialize;
use serde_json::{json, Value};

/// Names of the tools, as providers emit them.
pub const TOOL_NAMES: [&str; 4] = ["goal_create", "goal_list", "goal_update", "goal_cancel"];

/// Environment variable naming the dispatcher folder. Default: the general folder.
pub const ENV_DISPATCHER: &str = "ARCULA_BOTS_DISPATCHER_SPACE";

/// What the Veilleur is told besides the laws of its folder.
pub const DISPATCHER_PROMPT: &str = "You are the Veilleur, the dispatcher of this workspace. The owner talks to you in plain sentences. \
When a sentence states something to get done, call goal_create with the sentence in the owner's own words, the target folders only if they named some, \
a priority only if they said it is urgent, and a budget only if they gave an amount. Never invent a folder or a budget. \
If a sentence is unclear, ask one short question in the chat instead of creating a goal. \
Use goal_list to say where things stand, goal_update to change a goal and goal_cancel to drop one. \
You do not do the work yourself in the chat: a goal gets a plan ticket, you decompose it into tickets for the branches, and the branches do them.";

/// Whether a tool name belongs to the goal tools (known or not).
pub fn is_goal_tool(name: &str) -> bool {
    name.starts_with("goal_")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateArgs {
    text: String,
    folders: Option<Vec<String>>,
    priority: Option<i64>,
    budget: Option<f64>,
    currency: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateArgs {
    goal: i64,
    text: Option<String>,
    priority: Option<i64>,
    folders: Option<Vec<String>>,
    /// `null` removes the cap.
    #[serde(default, deserialize_with = "double_option")]
    budget: Option<Option<f64>>,
    currency: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdArgs {
    goal: i64,
}

fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

fn args<T: serde::de::DeserializeOwned>(input: &Value) -> Result<T, String> {
    let input = if input.is_null() { json!({}) } else { input.clone() };
    serde_json::from_value(input).map_err(|error| error.to_string())
}

/// An amount in the owner's unit as millionths.
pub fn micro_of(amount: f64) -> Result<u64, String> {
    if !amount.is_finite() || amount < 0.0 || amount > 1e9 {
        return Err("a budget is a positive amount".into());
    }
    Ok((amount * 1_000_000.0).round() as u64)
}

/// The goal as the API and the tools show it.
pub fn goal_json(store: &Store, account: &str, goal: &Goal) -> Value {
    let progress = store.autonomy_goal_progress(account, goal).unwrap_or_default();
    let (spent, complete) = store.autonomy_goal_spent(account, goal).unwrap_or((0, false));
    let plan = store.autonomy_goal_plan(account, goal).ok().flatten();
    json!({
        "id": goal.id,
        "text": goal.text,
        "owner": goal.owner,
        "status": goal.status,
        "priority": goal.priority,
        "folders": goal.folders,
        "budget_cap": goal.budget_cap_micro.map(|micro| json!({ "amount": micro as f64 / 1e6, "currency": goal.currency })),
        "spent": { "amount": spent as f64 / 1e6, "currency": goal.currency, "complete": complete },
        "plan_ticket": goal.plan_card.as_ref().map(|id| json!({ "id": id, "state": plan.as_ref().map(|p| p.1.as_str()) })),
        "question": plan.and_then(|p| p.2),
        "progress": progress,
        "created_at": goal.created_at,
        "updated_at": goal.updated_at,
    })
}

/// Runs one goal tool for the dispatcher. `Err` is a message for the transcript.
pub fn run(store: &Store, account: &str, dispatcher: &str, name: &str, input: &Value, now: i64) -> Result<Value, String> {
    let short = |goal: &Goal| json!({ "id": goal.id, "text": goal.text, "status": goal.status, "priority": goal.priority });
    match name {
        "goal_create" => {
            let a: CreateArgs = args(input)?;
            let budget = match a.budget {
                Some(amount) => Some((micro_of(amount)?, a.currency.clone().unwrap_or_else(|| "EUR".into()))),
                None => None,
            };
            let goal = store
                .autonomy_goal_create(
                    account,
                    account,
                    dispatcher,
                    &a.text,
                    &a.folders.unwrap_or_default(),
                    a.priority.unwrap_or(0),
                    budget.as_ref().map(|(micro, currency)| (*micro, currency.as_str())),
                    &Actor::Bot(dispatcher.to_string()),
                    now,
                )
                .map_err(|error| error.to_string())?;
            Ok(json!({ "goal": short(&goal), "plan_ticket": goal.plan_card }))
        }
        "goal_list" => {
            let goals = store.autonomy_goals(account, true).map_err(|error| error.to_string())?;
            Ok(json!({ "goals": goals.iter().map(|goal| {
                let full = goal_json(store, account, goal);
                json!({ "id": goal.id, "text": goal.text, "status": goal.status, "progress": full["progress"], "question": full["question"] })
            }).collect::<Vec<_>>() }))
        }
        "goal_update" => {
            let a: UpdateArgs = args(input)?;
            let patch = GoalPatch {
                text: a.text,
                priority: a.priority,
                folders: a.folders,
                budget_cap_micro: match a.budget {
                    None => None,
                    Some(None) => Some(None),
                    Some(Some(amount)) => Some(Some(micro_of(amount)?)),
                },
                currency: a.currency,
                status: a.status,
            };
            let goal = store.autonomy_goal_update(account, a.goal, &patch, now).map_err(|error| error.to_string())?;
            Ok(json!({ "goal": short(&goal) }))
        }
        "goal_cancel" => {
            let a: IdArgs = args(input)?;
            let goal = store.autonomy_goal_close(account, a.goal, "cancelled", "the Veilleur", now).map_err(|error| error.to_string())?;
            Ok(json!({ "goal": short(&goal) }))
        }
        other => Err(format!("unknown goal tool `{other}` (known: {})", TOOL_NAMES.join(", "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_typed_and_unknown_fields_are_refused() {
        let store = Store::in_memory().unwrap();
        store.bot_ensure("a", "assistants", 1).unwrap();
        assert!(run(&store, "a", "assistants", "goal_create", &json!({ "text": "x", "state": "done" }), 1).is_err());
        assert!(run(&store, "a", "assistants", "goal_create", &json!({}), 1).is_err());
        assert!(run(&store, "a", "assistants", "goal_delete", &json!({}), 1).is_err());
        assert!(run(&store, "a", "assistants", "goal_create", &json!({ "text": "x", "budget": -1 }), 1).is_err());
        let made = run(&store, "a", "assistants", "goal_create", &json!({ "text": "Tidy up", "budget": 2.5, "priority": 3 }), 1).unwrap();
        assert_eq!(made["goal"]["id"], 1);
        let listed = run(&store, "a", "assistants", "goal_list", &Value::Null, 2).unwrap();
        assert_eq!(listed["goals"][0]["status"], "planning");
        let updated = run(&store, "a", "assistants", "goal_update", &json!({ "goal": 1, "budget": null, "status": "paused" }), 3).unwrap();
        assert_eq!(updated["goal"]["status"], "paused");
        assert!(store.autonomy_goal("a", 1).unwrap().unwrap().budget_cap_micro.is_none());
        run(&store, "a", "assistants", "goal_cancel", &json!({ "goal": 1 }), 4).unwrap();
        assert!(run(&store, "a", "assistants", "goal_update", &json!({ "goal": 1, "priority": 1 }), 5).is_err());
    }

    #[test]
    fn amounts_are_checked() {
        assert_eq!(micro_of(5.0), Ok(5_000_000));
        assert_eq!(micro_of(0.000001), Ok(1));
        assert!(micro_of(f64::NAN).is_err());
        assert!(micro_of(-0.5).is_err());
    }

    #[test]
    fn the_goal_json_has_the_documented_members() {
        let store = Store::in_memory().unwrap();
        run(&store, "a", "assistants", "goal_create", &json!({ "text": "Tidy up", "budget": 5.0 }), 1).unwrap();
        let goal = store.autonomy_goal("a", 1).unwrap().unwrap();
        let value = goal_json(&store, "a", &goal);
        for key in ["id", "text", "owner", "status", "priority", "folders", "budget_cap", "spent", "plan_ticket", "question", "progress", "created_at", "updated_at"] {
            assert!(value.get(key).is_some(), "missing {key}");
        }
        assert_eq!(value["budget_cap"]["amount"], 5.0);
        assert_eq!(value["progress"]["percent"], 0);
        assert_eq!(value["spent"]["complete"], true);
    }
}
