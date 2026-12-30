// SPDX-License-Identifier: AGPL-3.0-only
//! Command line of the autonomy engine: `scribe bots autonomy ...`, `scribe bots goal ...`,
//! `scribe bots folder ...`.
//!
//! Two ways in. By default the commands open the account database next to the instance
//! database (unencrypted accounts only). With `--url`, and the local token in
//! `ARCULA_BOTS_LOCAL_TOKEN`, they call the routes of a running server instead: this is the way
//! for an encrypted account. Switches (`pause`, `resume`, `kill`, `run-once`) only write the
//! control row; the running server reads it on its next beat.

use std::path::{Path, PathBuf};

use arcula_core::tickets::Actor;
use arcula_core::Store;
use clap::{Args, Subcommand};
use serde_json::{json, Value};

use super::goals::{goal_json, micro_of};

/// Where the command acts.
#[derive(Args, Clone, Debug, Default)]
pub struct Target {
    /// Account (default: the only account of the instance).
    #[arg(long)]
    pub account: Option<String>,
    /// Account database to open (default `<instance>/accounts/<account>/arcula.db`).
    #[arg(long)]
    pub account_db: Option<PathBuf>,
    /// Base URL of a running server, for an encrypted account (token in `ARCULA_BOTS_LOCAL_TOKEN`).
    #[arg(long)]
    pub url: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum AutonomyCmd {
    /// Show the heartbeat, the queue, the running runs, the spending and the last journal lines.
    Status {
        #[command(flatten)]
        target: Target,
        /// Print JSON.
        #[arg(long)]
        json: bool,
        /// Exit with 2 when the heartbeat is older than `--max-age` (for a backstop timer).
        #[arg(long)]
        check: bool,
        /// Longest age of the heartbeat for `--check`, in seconds.
        #[arg(long, default_value_t = 180)]
        max_age: i64,
    },
    /// Stop starting runs; the ones going finish.
    Pause {
        #[command(flatten)]
        target: Target,
    },
    /// Start again; also lifts the kill switch.
    Resume {
        #[command(flatten)]
        target: Target,
    },
    /// The kill switch: stop every run and start nothing until `resume`.
    Kill {
        #[command(flatten)]
        target: Target,
    },
    /// Ask for one pass now, even while paused.
    RunOnce {
        #[command(flatten)]
        target: Target,
    },
}

#[derive(Subcommand, Debug)]
pub enum GoalCmd {
    /// Tell the Veilleur what you want, in a sentence.
    Add {
        #[command(flatten)]
        target: Target,
        sentence: String,
        /// Target folder (repeat for several; none lets the Veilleur choose).
        #[arg(long = "folder")]
        folders: Vec<String>,
        #[arg(long, default_value_t = 0)]
        priority: i64,
        /// Budget cap, in euros (estimated cost, see docs/bots-autonomy.md).
        #[arg(long)]
        budget_eur: Option<f64>,
    },
    /// List the open goals with their progress.
    List {
        #[command(flatten)]
        target: Target,
        /// Include the done and cancelled goals.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Close a goal as done.
    Done {
        #[command(flatten)]
        target: Target,
        id: i64,
    },
    /// Close a goal as cancelled.
    Cancel {
        #[command(flatten)]
        target: Target,
        id: i64,
    },
}

#[derive(Subcommand, Debug)]
pub enum FolderCmd {
    /// Stop autonomous work in a folder.
    Pause {
        #[command(flatten)]
        target: Target,
        space: String,
    },
    /// Allow autonomous work in a folder again.
    Resume {
        #[command(flatten)]
        target: Target,
        space: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum BudgetCmd {
    /// Show the tree of pools with what was spent and what is left.
    Show {
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        json: bool,
    },
    /// Set (or with no maximum, remove) the pool of a folder. A pool that would break a rule is refused.
    Set {
        #[command(flatten)]
        target: Target,
        space: String,
        /// `day` or `week`.
        #[arg(long, default_value = "day")]
        period: String,
        #[arg(long)]
        max_tokens: Option<u64>,
        /// Maximum estimated cost, in the unit of the rates.
        #[arg(long)]
        max_cost: Option<f64>,
        #[arg(long, default_value_t = 80)]
        soft_percent: u32,
    },
}

#[derive(Subcommand, Debug)]
pub enum WorkerCmd {
    /// Create a disposable worker (as the owner, or as the manager named by `--creator`).
    Spawn {
        #[command(flatten)]
        target: Target,
        /// Folder of the worker.
        space: String,
        task: String,
        /// Manager folder that creates it; the owner when absent.
        #[arg(long)]
        creator: Option<String>,
        /// Ticket the result is attached to.
        #[arg(long)]
        ticket: Option<String>,
        #[arg(long)]
        max_tokens: Option<u64>,
        #[arg(long)]
        max_cost: Option<f64>,
        #[arg(long, default_value_t = 600)]
        wall_seconds: i64,
        #[arg(long, default_value_t = 3600)]
        ttl_seconds: i64,
    },
    /// List the workers.
    List {
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        all: bool,
    },
    /// Stop a worker.
    Cancel {
        #[command(flatten)]
        target: Target,
        id: i64,
    },
}

#[derive(Subcommand, Debug)]
pub enum ModeCmd {
    /// Show the mode of every folder and where it comes from.
    Show {
        #[command(flatten)]
        target: Target,
    },
    /// Set the mode of a folder: `plan`, `exec`, `hybrid`, or `default` to go back to the default.
    Set {
        #[command(flatten)]
        target: Target,
        space: String,
        mode: String,
    },
}

enum Link {
    Db { store: Store, account: String, dispatcher: String },
    Http { base: String, token: String },
}

fn open(instance_db: &Path, target: &Target) -> Result<Link, String> {
    if let Some(url) = &target.url {
        let token = std::env::var("ARCULA_BOTS_LOCAL_TOKEN").map_err(|_| "set ARCULA_BOTS_LOCAL_TOKEN to use --url".to_string())?;
        return Ok(Link::Http { base: url.trim_end_matches('/').to_string(), token });
    }
    let account = match &target.account {
        Some(account) => account.clone(),
        None => {
            let meta = Store::open(instance_db).map_err(|e| format!("unreadable database: {e}"))?;
            let mut accounts = meta.accounts().map_err(|e| e.to_string())?;
            if accounts.len() != 1 {
                return Err("name the account with --account".into());
            }
            accounts.remove(0)
        }
    };
    if account.is_empty() || account == "." || account == ".." || account.contains(['/', '\\', '\0']) {
        return Err("invalid account".into());
    }
    let dir = instance_db.parent().unwrap_or_else(|| Path::new(".")).join("accounts").join(&account);
    if crate::keyring::Keyring::path(&dir).exists() && target.account_db.is_none() {
        return Err("encrypted account: use --url with the token of a running server".into());
    }
    let db = target.account_db.clone().unwrap_or_else(|| dir.join("arcula.db"));
    if !db.exists() {
        return Err(format!("account database not found: {}", db.display()));
    }
    let store = Store::open(&db).map_err(|e| format!("unreadable database: {e}"))?;
    let config = crate::bots::BotsConfig::from_env();
    let dispatcher = std::env::var(super::goals::ENV_DISPATCHER).ok().filter(|v| !v.trim().is_empty()).unwrap_or(config.general_space);
    Ok(Link::Db { store, account, dispatcher })
}

fn http(base: &str, token: &str, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let url = format!("{base}/api/bots/v1/autonomy/{path}");
    let auth = format!("Bearer {token}");
    let result = match (method, body) {
        ("GET", _) => ureq::get(&url).header("Authorization", &auth).call(),
        ("PUT", Some(body)) => ureq::put(&url).header("Authorization", &auth).send_json(body),
        (_, body) => ureq::post(&url).header("Authorization", &auth).send_json(body.unwrap_or_else(|| json!({}))),
    };
    let mut response = result.map_err(|e| format!("the server answered: {e}"))?;
    response.body_mut().read_json::<Value>().map_err(|e| e.to_string())
}

impl Link {
    fn now() -> i64 {
        arcula_core::now()
    }

    fn status(&self) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => store.autonomy_status(account, Self::now(), 15 * 60).map_err(|e| e.to_string()),
            Link::Http { base, token } => http(base, token, "GET", "status", None),
        }
    }

    fn control(&self, action: &str) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                let now = Self::now();
                match action {
                    "pause" => store.autonomy_set_paused(account, true, "cli", now),
                    "resume" => store.autonomy_set_paused(account, false, "cli", now),
                    "kill" => store.autonomy_set_killed(account, true, "cli", now),
                    _ => store.autonomy_request_run_once(account, now),
                }
                .map_err(|e| e.to_string())?;
                self.status()
            }
            Link::Http { base, token } => http(base, token, "POST", "control", Some(json!({ "action": action }))),
        }
    }

    fn goal_add(&self, sentence: &str, folders: &[String], priority: i64, budget_eur: Option<f64>) -> Result<Value, String> {
        match self {
            Link::Db { store, account, dispatcher } => {
                let budget = match budget_eur {
                    Some(amount) => Some(micro_of(amount)?),
                    None => None,
                };
                if !matches!(store.bot(account, dispatcher), Ok(Some(bot)) if bot.retired_at.is_none()) {
                    store.bot_ensure(account, dispatcher, Self::now()).map_err(|e| e.to_string())?;
                }
                let goal = store
                    .autonomy_goal_create(
                        account,
                        account,
                        dispatcher,
                        sentence,
                        folders,
                        priority,
                        budget.map(|micro| (micro, "EUR")),
                        &Actor::Person(account.clone()),
                        Self::now(),
                    )
                    .map_err(|e| e.to_string())?;
                Ok(json!({ "goal": goal_json(store, account, &goal) }))
            }
            Link::Http { base, token } => {
                let mut body = json!({ "text": sentence, "folders": folders, "priority": priority });
                if let Some(amount) = budget_eur {
                    body["budget_cap"] = json!({ "amount": amount, "currency": "EUR" });
                }
                http(base, token, "POST", "goals", Some(body))
            }
        }
    }

    fn goal_list(&self, all: bool) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                let _ = store.autonomy_goals_refresh(account, Self::now());
                let goals = store.autonomy_goals(account, !all).map_err(|e| e.to_string())?;
                Ok(json!({ "goals": goals.iter().map(|goal| goal_json(store, account, goal)).collect::<Vec<_>>() }))
            }
            Link::Http { base, token } => http(base, token, "GET", if all { "goals?status=all" } else { "goals" }, None),
        }
    }

    fn goal_close(&self, id: i64, status: &str) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                let goal = store.autonomy_goal_close(account, id, status, "cli", Self::now()).map_err(|e| e.to_string())?;
                Ok(json!({ "goal": goal_json(store, account, &goal) }))
            }
            Link::Http { base, token } => http(base, token, "POST", &format!("goals/{id}/{}", if status == "done" { "done" } else { "cancel" }), None),
        }
    }

    fn tree(store: &Store, account: &str) -> arcula_core::bots::autonomy::budgets::Tree {
        store.state().map(|memory| crate::bots::api::visible(&memory, account)).unwrap_or_default()
    }

    fn budgets(&self) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => store.autonomy_budget_tree(account, &Self::tree(store, account), None, Self::now()).map_err(|e| e.to_string()),
            Link::Http { base, token } => http(base, token, "GET", "budgets", None),
        }
    }

    fn budget_set(&self, space: &str, period: &str, tokens: Option<u64>, cost: Option<f64>, soft: u32) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                let period = arcula_core::bots::autonomy::pacing::Period::parse(period).ok_or("the period is day or week")?;
                let cost = match cost {
                    Some(amount) => Some(micro_of(amount)?),
                    None => None,
                };
                let author = arcula_core::bots::autonomy::budgets::Author::Owner(account.clone());
                let tree = Self::tree(store, account);
                store.autonomy_budget_set(account, &tree, &author, space, period, tokens, cost, soft, Self::now()).map_err(|e| e.to_string())?;
                store.autonomy_budget_tree(account, &tree, Some(space), Self::now()).map_err(|e| e.to_string())
            }
            Link::Http { base, token } => http(
                base,
                token,
                "PUT",
                &format!("budgets/{space}"),
                Some(json!({ "period": period, "max_tokens": tokens, "max_cost": cost, "soft_percent": soft })),
            ),
        }
    }

    fn mode_set(&self, space: &str, mode: &str) -> Result<Value, String> {
        let parsed = match mode {
            "default" => None,
            other => Some(arcula_core::bots::autonomy::modes::Mode::parse(other).ok_or("the mode is plan, exec, hybrid or default")?),
        };
        match self {
            Link::Db { store, account, .. } => {
                let rows = store.autonomy_mode_set(account, space, parsed, &Self::tree(store, account)).map_err(|e| e.to_string())?;
                Ok(json!({ "modes": rows.iter().map(|r| json!({ "space": r.space, "mode": r.mode.as_str(), "source": r.source })).collect::<Vec<_>>() }))
            }
            Link::Http { base, token } => http(base, token, "PUT", &format!("modes/{space}"), Some(json!({ "mode": parsed.map(|m| m.as_str()) }))),
        }
    }

    fn modes(&self) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                let rows = store.autonomy_modes_refresh(account, &Self::tree(store, account)).map_err(|e| e.to_string())?;
                Ok(json!({ "modes": rows.iter().map(|r| json!({ "space": r.space, "mode": r.mode.as_str(), "source": r.source })).collect::<Vec<_>>() }))
            }
            Link::Http { base, token } => http(base, token, "GET", "modes", None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn worker_spawn(&self, creator: Option<String>, space: &str, task: &str, ticket: Option<String>, tokens: Option<u64>, cost: Option<f64>, wall: i64, ttl: i64) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                let request = arcula_core::bots::autonomy::workers::SpawnRequest {
                    creator: creator.clone().unwrap_or_else(|| "owner".into()),
                    creator_worker: None,
                    space: space.into(),
                    ticket,
                    task: task.into(),
                    max_tokens: tokens,
                    max_cost_micro: match cost {
                        Some(amount) => Some(micro_of(amount)?),
                        None => None,
                    },
                    wall_secs: wall,
                    ttl_secs: ttl,
                    tools: None,
                    harness: None,
                    model: None,
                    roles: Vec::new(),
                };
                let mode = creator.as_deref().and_then(|c| store.autonomy_mode_of(account, c).ok());
                let worker = super::tools::spawn(store, account, &request, mode, &Self::tree(store, account), Default::default(), Self::now()).map_err(|e| e.to_string())?;
                Ok(json!({ "worker": { "id": worker.id, "space": worker.space, "state": worker.state } }))
            }
            Link::Http { base, token } => http(
                base,
                token,
                "POST",
                "workers",
                Some(json!({ "creator": creator, "space": space, "task": task, "ticket": ticket, "max_tokens": tokens, "max_cost": cost, "wall_seconds": wall, "ttl_seconds": ttl })),
            ),
        }
    }

    fn workers(&self, all: bool) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                let list = store.autonomy_workers(account, all).map_err(|e| e.to_string())?;
                Ok(json!({ "workers": list.iter().map(|w| json!({ "id": w.id, "space": w.space, "state": w.state, "outcome": w.outcome, "result": w.result })).collect::<Vec<_>>() }))
            }
            Link::Http { base, token } => http(base, token, "GET", if all { "workers?status=all" } else { "workers" }, None),
        }
    }

    fn worker_cancel(&self, id: i64) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                if store.autonomy_worker_cancel(account, id, Self::now()).map_err(|e| e.to_string())? {
                    Ok(json!({ "cancelled": id }))
                } else {
                    Err("no such live worker".into())
                }
            }
            Link::Http { base, token } => http(base, token, "POST", &format!("workers/{id}/cancel"), None),
        }
    }

    fn folder_set(&self, space: &str, enabled: bool) -> Result<Value, String> {
        match self {
            Link::Db { store, account, .. } => {
                let cap = store.autonomy_folders(account).map_err(|e| e.to_string())?.get(space).map_or(1, |(_, cap)| *cap);
                store.autonomy_folder_set(account, space, enabled, cap).map_err(|e| e.to_string())?;
                Ok(json!({ "space": space, "enabled": enabled, "max_concurrent": cap }))
            }
            Link::Http { base, token } => http(base, token, "PUT", &format!("folders/{space}"), Some(json!({ "enabled": enabled }))),
        }
    }
}

fn print_status(status: &Value) {
    let text = |key: &str| status[key].as_str().unwrap_or("?").to_string();
    let number = |key: &str| status[key].as_i64().unwrap_or(0);
    println!("State:        {}", text("state"));
    println!("Queue:        {} feasible ticket(s)", number("queue_depth"));
    println!("Running:      {} run(s), {} stuck", number("running_count"), number("stuck_count"));
    match status["last_tick_age_seconds"].as_i64() {
        Some(age) => println!("Heartbeat:    {age} s ago ({})", text("last_tick_note")),
        None => println!("Heartbeat:    none yet (the loop has not run)"),
    }
    if let Some(runs) = status["running"].as_array() {
        for run in runs {
            println!(
                "  run {} in {} on {}: silent for {} s",
                run["id"],
                run["space"].as_str().unwrap_or("?"),
                run["ticket"].as_str().unwrap_or("?").chars().take(8).collect::<String>(),
                run["silent_seconds"]
            );
        }
    }
    if let Some(harnesses) = status["spend_today"]["by_harness"].as_object() {
        for (harness, spend) in harnesses {
            let day = &spend["day"];
            println!(
                "Today:        {harness}: {} run(s), {} tokens in, {} out, about {} (estimate{})",
                day["runs"],
                day["input_tokens"],
                day["output_tokens"],
                day["estimated_cost_micro_usd"].as_i64().unwrap_or(0) as f64 / 1e6,
                if day["cost_complete"] == json!(false) { ", incomplete: no rate" } else { "" }
            );
        }
    }
    if let Some(lines) = status["journal"].as_array() {
        for line in lines.iter().take(5) {
            println!("Journal:      {}", line["line"].as_str().unwrap_or(""));
        }
    }
}

/// Runs `scribe bots autonomy ...`. Returns the exit code.
pub fn run_autonomy(instance_db: &Path, cmd: AutonomyCmd) -> Result<i32, String> {
    match cmd {
        AutonomyCmd::Status { target, json, check, max_age } => {
            let status = open(instance_db, &target)?.status()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&status).map_err(|e| e.to_string())?);
            } else {
                print_status(&status);
            }
            if check {
                let age = status["last_tick_age_seconds"].as_i64();
                if status["killed"] == json!(true) || status["paused"] == json!(true) {
                    return Ok(0);
                }
                if age.is_none_or(|age| age > max_age) {
                    eprintln!("The autonomy loop has no recent heartbeat.");
                    return Ok(2);
                }
            }
            Ok(0)
        }
        AutonomyCmd::Pause { target } => control(instance_db, &target, "pause"),
        AutonomyCmd::Resume { target } => control(instance_db, &target, "resume"),
        AutonomyCmd::Kill { target } => control(instance_db, &target, "kill"),
        AutonomyCmd::RunOnce { target } => control(instance_db, &target, "run_once"),
    }
}

fn control(instance_db: &Path, target: &Target, action: &str) -> Result<i32, String> {
    let status = open(instance_db, target)?.control(action)?;
    println!("Done: {action}. State is now {}.", status["state"].as_str().unwrap_or("?"));
    Ok(0)
}

fn print_goal(goal: &Value) {
    let progress = &goal["progress"];
    println!(
        "{:>4}  {:<9} {:>3}%  {}/{} ticket(s)  {}",
        goal["id"],
        goal["status"].as_str().unwrap_or("?"),
        progress["percent"],
        progress["done"],
        progress["total"],
        goal["text"].as_str().unwrap_or("")
    );
    if let Some(question) = goal["question"].as_str() {
        println!("      The Veilleur asks: {question}");
    }
}

/// Runs `scribe bots goal ...`.
pub fn run_goal(instance_db: &Path, cmd: GoalCmd) -> Result<i32, String> {
    match cmd {
        GoalCmd::Add { target, sentence, folders, priority, budget_eur } => {
            let made = open(instance_db, &target)?.goal_add(&sentence, &folders, priority, budget_eur)?;
            print_goal(&made["goal"]);
        }
        GoalCmd::List { target, all, json } => {
            let listed = open(instance_db, &target)?.goal_list(all)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&listed).map_err(|e| e.to_string())?);
            } else if let Some(goals) = listed["goals"].as_array() {
                if goals.is_empty() {
                    println!("No goal.");
                }
                goals.iter().for_each(print_goal);
            }
        }
        GoalCmd::Done { target, id } => print_goal(&open(instance_db, &target)?.goal_close(id, "done")?["goal"]),
        GoalCmd::Cancel { target, id } => print_goal(&open(instance_db, &target)?.goal_close(id, "cancelled")?["goal"]),
    }
    Ok(0)
}

/// Runs `scribe bots folder ...`.
pub fn run_folder(instance_db: &Path, cmd: FolderCmd) -> Result<i32, String> {
    let (target, space, enabled) = match cmd {
        FolderCmd::Pause { target, space } => (target, space, false),
        FolderCmd::Resume { target, space } => (target, space, true),
    };
    open(instance_db, &target)?.folder_set(&space, enabled)?;
    println!("Folder {space}: autonomous work {}.", if enabled { "allowed" } else { "paused" });
    Ok(0)
}

fn print_budget(node: &Value, depth: usize) {
    let pad = "  ".repeat(depth);
    let day = &node["pools"]["day"];
    let week = &node["pools"]["week"];
    let show = |pool: &Value| match pool["max_tokens"].as_u64() {
        Some(max) => format!("{} / {max} tokens, {} left", pool["spent_tokens"], pool["remaining_tokens"]),
        None => format!("{} tokens, no cap", pool["spent_tokens"]),
    };
    let flags = if node["paused"] == json!(true) { " [paused]" } else if node["slow"] == json!(true) { " [slowed]" } else { "" };
    println!("{pad}{}{flags}  day: {}  week: {}", node["space"].as_str().unwrap_or("?"), show(day), show(week));
    if let Some(children) = node["children"].as_array() {
        children.iter().for_each(|child| print_budget(child, depth + 1));
    }
}

/// Runs `scribe bots budget ...`.
pub fn run_budget(instance_db: &Path, cmd: BudgetCmd) -> Result<i32, String> {
    match cmd {
        BudgetCmd::Show { target, json } => {
            let view = open(instance_db, &target)?.budgets()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&view).map_err(|e| e.to_string())?);
            } else if let Some(roots) = view["budgets"].as_array() {
                roots.iter().for_each(|node| print_budget(node, 0));
            }
        }
        BudgetCmd::Set { target, space, period, max_tokens, max_cost, soft_percent } => {
            let view = open(instance_db, &target)?.budget_set(&space, &period, max_tokens, max_cost, soft_percent)?;
            print_budget(&view, 0);
        }
    }
    Ok(0)
}

/// Runs `scribe bots worker ...`.
pub fn run_worker(instance_db: &Path, cmd: WorkerCmd) -> Result<i32, String> {
    match cmd {
        WorkerCmd::Spawn { target, space, task, creator, ticket, max_tokens, max_cost, wall_seconds, ttl_seconds } => {
            let made = open(instance_db, &target)?.worker_spawn(creator, &space, &task, ticket, max_tokens, max_cost, wall_seconds, ttl_seconds)?;
            println!("Worker {} created in {}.", made["worker"]["id"], made["worker"]["space"].as_str().unwrap_or("?"));
        }
        WorkerCmd::List { target, all } => {
            let listed = open(instance_db, &target)?.workers(all)?;
            for worker in listed["workers"].as_array().into_iter().flatten() {
                println!("{:>4}  {:<9} {:<10} {}  {}", worker["id"], worker["state"].as_str().unwrap_or("?"), worker["outcome"].as_str().unwrap_or(""), worker["space"].as_str().unwrap_or("?"), worker["result"].as_str().unwrap_or("").chars().take(60).collect::<String>());
            }
        }
        WorkerCmd::Cancel { target, id } => {
            open(instance_db, &target)?.worker_cancel(id)?;
            println!("Worker {id}: stop asked.");
        }
    }
    Ok(0)
}

/// Runs `scribe bots mode ...`.
pub fn run_mode(instance_db: &Path, cmd: ModeCmd) -> Result<i32, String> {
    let (target, set) = match cmd {
        ModeCmd::Show { target } => (target, None),
        ModeCmd::Set { target, space, mode } => (target, Some((space, mode))),
    };
    let link = open(instance_db, &target)?;
    let view = match set {
        Some((space, mode)) => link.mode_set(&space, &mode)?,
        None => link.modes()?,
    };
    for row in view["modes"].as_array().into_iter().flatten() {
        println!("{:<10} {}  ({})", row["mode"].as_str().unwrap_or("?"), row["space"].as_str().unwrap_or("?"), row["source"].as_str().unwrap_or(""));
    }
    if view["modes"].is_null() {
        println!("{:<10} {}  ({})", view["mode"].as_str().unwrap_or("?"), view["space"].as_str().unwrap_or("?"), view["source"].as_str().unwrap_or(""));
    }
    Ok(0)
}
