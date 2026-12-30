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
