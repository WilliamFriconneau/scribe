// SPDX-License-Identifier: AGPL-3.0-only
//! Disposable workers: a manager creates a bot that lives for one task and is then deleted.
//!
//! A worker is a run with its own temporary identity. It is not a folder bot and not a node of
//! the tree: it works through the bot setup of a target folder (harness, model, laws) inside the
//! perimeter of its creator. Its life: `created`, `running`, `reported` (the result is known and
//! attached to the originating ticket), `disposed` (its scratch workspace and profile are gone;
//! the result and the transcript stay in the journal and the database).
//!
//! The server enforces, whoever asks:
//!
//! - only a manager (a plan bot) creates workers; **no worker creates workers** (depth
//!   1; the limit is a setting);
//! - the target folder is inside the perimeter of the creator;
//! - the tools of a worker are a subset of the grants of its creator;
//! - the budget (tokens or cost, wall clock, time to live) is required, bounded, and never wider
//!   than what the creator's pool still holds today;
//! - a limit of live workers per manager and per domain (a domain is a root folder and all below);
//! - its spending is counted in the pools above its folder and in the global pacing.

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::store::Store;

use super::budgets::{chain, subtree, Tree};
use super::pacing::Period;
use super::modes::Mode;

/// Server-side limits on workers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerLimits {
    pub per_manager: i64,
    pub per_domain: i64,
    /// Depth of workers: 1 means that no worker creates workers.
    pub max_depth: i64,
    pub max_wall_secs: i64,
    pub max_ttl_secs: i64,
    pub max_tokens: u64,
}

impl Default for WorkerLimits {
    fn default() -> Self {
        WorkerLimits { per_manager: 3, per_domain: 6, max_depth: 1, max_wall_secs: 3600, max_ttl_secs: 86_400, max_tokens: 2_000_000 }
    }
}

/// Resolves the permanent roles that a worker may wear (a role carries laws, skills and a tool
/// ceiling). The roles themselves live elsewhere; the worker loop only asks.
pub trait RoleResolver {
    /// The tool ceiling of a role, `None` when the role is unknown.
    fn tool_ceiling(&self, role: &str) -> Option<Vec<String>>;
    /// The effective instructions of the roles (laws and skills), for the task of the worker.
    fn instructions(&self, roles: &[String]) -> String;
}

/// No role is available: every role is refused until a resolver is installed.
pub struct NoRoles;

impl RoleResolver for NoRoles {
    fn tool_ceiling(&self, _role: &str) -> Option<Vec<String>> {
        None
    }

    fn instructions(&self, _roles: &[String]) -> String {
        String::new()
    }
}

/// A request to create a worker.
#[derive(Clone, Debug)]
pub struct SpawnRequest {
    /// The folder of the manager that asks (`owner` for the owner at the API).
    pub creator: String,
    /// The worker that asks, when the creator is itself a worker.
    pub creator_worker: Option<i64>,
    pub space: String,
    /// The ticket the result is attached to.
    pub ticket: Option<String>,
    pub task: String,
    pub max_tokens: Option<u64>,
    pub max_cost_micro: Option<u64>,
    pub wall_secs: i64,
    pub ttl_secs: i64,
    /// `None` takes the grants of the creator.
    pub tools: Option<Vec<String>>,
    pub harness: Option<String>,
    pub model: Option<String>,
    /// Permanent roles the worker wears, in addition to its task. A role is never wider than the
    /// grants of the creator.
    pub roles: Vec<String>,
}

/// What the server knows when it checks a request.
pub struct SpawnContext<'a> {
    pub tree: &'a Tree,
    /// `None` for the owner: no mode, no perimeter.
    pub creator_mode: Option<Mode>,
    /// The tools the creator is granted.
    pub creator_tools: &'a [String],
    /// The harness and model bound to the target folder.
    pub folder_harness: Option<(String, Option<String>)>,
    /// Providers the account configured and enabled.
    pub known_harnesses: &'a [String],
    pub limits: WorkerLimits,
    pub roles: &'a dyn RoleResolver,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Worker {
    pub id: i64,
    pub creator: String,
    pub depth: i64,
    pub space: String,
    pub ticket: Option<String>,
    pub task: String,
    pub harness: String,
    pub model: Option<String>,
    pub tools: Vec<String>,
    pub roles: Vec<String>,
    pub max_tokens: Option<u64>,
    pub max_cost_micro: Option<u64>,
    pub wall_secs: i64,
    pub ttl_until: i64,
    pub state: String,
    pub outcome: String,
    pub result: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub bot_run_id: Option<i64>,
    pub owner_pid: Option<u32>,
    pub owner_start: Option<u64>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub last_event_at: Option<i64>,
    pub finished_at: Option<i64>,
}

const COLUMNS: &str = "id, creator, depth, space, ticket, task, harness, model, tools, roles, max_tokens, max_cost_micro, wall_secs, ttl_until,
    state, outcome, result, input_tokens, output_tokens, bot_run_id, owner_pid, owner_start, created_at, started_at, last_event_at, finished_at";

fn worker_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Worker> {
    let tools: String = row.get(8)?;
    let roles: String = row.get(9)?;
    Ok(Worker {
        id: row.get(0)?,
        creator: row.get(1)?,
        depth: row.get(2)?,
        space: row.get(3)?,
        ticket: row.get(4)?,
        task: row.get(5)?,
        harness: row.get(6)?,
        model: row.get(7)?,
        tools: serde_json::from_str(&tools).unwrap_or_default(),
        roles: serde_json::from_str::<Vec<String>>(&roles).unwrap_or_default(),
        max_tokens: row.get::<_, Option<i64>>(10)?.map(|v| v as u64),
        max_cost_micro: row.get::<_, Option<i64>>(11)?.map(|v| v as u64),
        wall_secs: row.get(12)?,
        ttl_until: row.get(13)?,
        state: row.get(14)?,
        outcome: row.get(15)?,
        result: row.get(16)?,
        input_tokens: row.get::<_, i64>(17)? as u64,
        output_tokens: row.get::<_, i64>(18)? as u64,
        bot_run_id: row.get(19)?,
        owner_pid: row.get::<_, Option<i64>>(20)?.map(|v| v as u32),
        owner_start: row.get::<_, Option<i64>>(21)?.map(|v| v as u64),
        created_at: row.get(22)?,
        started_at: row.get(23)?,
        last_event_at: row.get(24)?,
        finished_at: row.get(25)?,
    })
}

fn refuse<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

/// The tool name without its rule: `Bash(git *)` is `Bash`.
fn builtin(tool: &str) -> &str {
    tool.split('(').next().unwrap_or(tool).trim()
}

impl Store {
    /// Checks a request against every rule and creates the worker. A refusal is an
    /// `Error::Invalid` with the reason.
    pub fn autonomy_worker_spawn(&self, account: &str, req: &SpawnRequest, ctx: &SpawnContext<'_>, now: i64) -> Result<Worker> {
        let limits = &ctx.limits;
        let task = req.task.trim();
        if task.is_empty() || task.chars().count() > 2000 {
            return refuse("a worker needs a task of 1 to 2000 characters");
        }
        // Who may ask.
        let owner = req.creator == "owner";
        if !owner {
            if ctx.creator_mode != Some(Mode::Plan) {
                return refuse("only a manager (a plan bot) creates workers");
            }
            if !ctx.tree.contains_key(&req.creator) {
                return refuse("the creator is not a folder");
            }
        }
        let depth = match req.creator_worker {
            Some(parent) => {
                let parent_depth: i64 = self
                    .conn()
                    .query_row("SELECT depth FROM autonomy_workers WHERE id = ?1 AND account = ?2", params![parent, account], |row| row.get(0))
                    .optional()?
                    .unwrap_or(limits.max_depth);
                parent_depth + 1
            }
            None => 1,
        };
        if depth > limits.max_depth {
            return refuse("a worker does not create workers");
        }
        // Perimeter.
        if !ctx.tree.contains_key(&req.space) {
            return refuse("the target folder does not exist");
        }
        if !owner && !subtree(ctx.tree, &req.creator).contains(&req.space) {
            return refuse("the target folder is outside the perimeter of the creator");
        }
        let (harness, model) = match (&req.harness, &ctx.folder_harness) {
            (Some(harness), bound) => {
                let same = bound.as_ref().is_some_and(|(name, _)| name == harness);
                if !same && !ctx.known_harnesses.contains(harness) {
                    return refuse("that harness is not configured");
                }
                (harness.clone(), req.model.clone().or_else(|| bound.as_ref().and_then(|(_, model)| model.clone())))
            }
            (None, Some((harness, model))) => (harness.clone(), req.model.clone().or_else(|| model.clone())),
            (None, None) => return refuse("the target folder has no harness bound"),
        };
        // Budget.
        if req.max_tokens.is_none() && req.max_cost_micro.is_none() {
            return refuse("a worker needs a budget: tokens or cost");
        }
        if req.max_tokens.is_some_and(|t| t == 0 || t > limits.max_tokens) {
            return refuse(format!("the token budget is between 1 and {}", limits.max_tokens));
        }
        if req.max_cost_micro == Some(0) {
            return refuse("the cost budget is more than zero");
        }
        if !(10..=limits.max_wall_secs).contains(&req.wall_secs) {
            return refuse(format!("the wall-clock budget is between 10 and {} seconds", limits.max_wall_secs));
        }
        if !(60..=limits.max_ttl_secs).contains(&req.ttl_secs) {
            return refuse(format!("the time to live is between 60 and {} seconds", limits.max_ttl_secs));
        }
        if !owner {
            // Never wider than what the pools of the creator still hold today.
            for holder in chain(ctx.tree, &req.creator) {
                let Some(held) = self.autonomy_pool_held(account, ctx.tree, &holder, Period::Day)? else { continue };
                let used = self.autonomy_subtree_usage(account, ctx.tree, &holder, Period::Day, now, &[])?;
                if let (Some(asked), Some(max)) = (req.max_tokens, held.max_tokens) {
                    if asked > max.saturating_sub(used.tokens) {
                        return refuse(format!("the token budget is more than the pool of {holder} still holds today"));
                    }
                }
                if let (Some(asked), Some(max)) = (req.max_cost_micro, held.max_cost_micro) {
                    if asked > max.saturating_sub(used.cost_micro) {
                        return refuse(format!("the cost budget is more than the pool of {holder} still holds today"));
                    }
                }
            }
        }
        // Tools: a subset of what the creator is granted.
        let tools = match &req.tools {
            Some(list) => {
                if !owner {
                    for tool in list {
                        if !ctx.creator_tools.iter().any(|granted| granted == tool || builtin(granted) == builtin(tool) && granted == builtin(granted)) {
                            return refuse(format!("the tool {tool} is not among the grants of the creator"));
                        }
                    }
                }
                list.clone()
            }
            None => ctx.creator_tools.to_vec(),
        };
        // Roles: each is known, and its tool ceiling is inside the grants of the creator.
        if req.roles.len() > 5 {
            return refuse("a worker wears at most five roles");
        }
        for role in &req.roles {
            let Some(ceiling) = ctx.roles.tool_ceiling(role) else {
                return refuse(format!("the role {role} is not available"));
            };
            if !owner {
                for tool in &ceiling {
                    if !ctx.creator_tools.iter().any(|granted| granted == tool || builtin(granted) == builtin(tool) && granted == builtin(granted)) {
                        return refuse(format!("the role {role} reaches the tool {tool}, which is not among the grants of the creator"));
                    }
                }
            }
        }
        // Concurrency.
        let live = |sql: &str, key: &str| -> Result<i64> { Ok(self.conn().query_row(sql, params![account, key], |row| row.get(0))?) };
        if !owner {
            let mine = live("SELECT COUNT(*) FROM autonomy_workers WHERE account = ?1 AND creator = ?2 AND state IN ('created', 'running')", &req.creator)?;
            if mine >= limits.per_manager {
                return refuse(format!("{} already has {mine} live workers (the limit is {})", req.creator, limits.per_manager));
            }
        }
        let domain_root = chain(ctx.tree, if owner { &req.space } else { &req.creator }).pop().unwrap_or_default();
        let domain = serde_json::to_string(&subtree(ctx.tree, &domain_root))?;
        let in_domain = live(
            "SELECT COUNT(*) FROM autonomy_workers WHERE account = ?1 AND state IN ('created', 'running') AND space IN (SELECT value FROM json_each(?2))",
            &domain,
        )?;
        if in_domain >= limits.per_domain {
            return refuse(format!("the domain of {domain_root} already has {in_domain} live workers (the limit is {})", limits.per_domain));
        }
        self.conn().execute(
            "INSERT INTO autonomy_workers (account, creator, creator_worker, depth, space, ticket, task, harness, model, tools, max_tokens, max_cost_micro,
                                           wall_secs, ttl_until, created_at, roles)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                account,
                req.creator,
                req.creator_worker,
                depth,
                req.space,
                req.ticket,
                task,
                harness,
                model,
                serde_json::to_string(&tools)?,
                req.max_tokens.map(|v| v as i64),
                req.max_cost_micro.map(|v| v.min(i64::MAX as u64) as i64),
                req.wall_secs,
                now + req.ttl_secs,
                now,
                serde_json::to_string(&req.roles)?
            ],
        )?;
        let id = self.conn().last_insert_rowid();
        self.autonomy_journal(account, now, "worker", &id.to_string(), &format!("Worker {id} created by {} for {}: {}.", req.creator, req.space, task.chars().take(80).collect::<String>()))?;
        self.autonomy_worker(account, id)?.ok_or_else(|| Error::NotFound("worker".into()))
    }

    pub fn autonomy_worker(&self, account: &str, id: i64) -> Result<Option<Worker>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {COLUMNS} FROM autonomy_workers WHERE account = ?1 AND id = ?2"), params![account, id], worker_row)
            .optional()?)
    }

    /// The workers, newest first. Disposed ones only when asked.
    pub fn autonomy_workers(&self, account: &str, with_disposed: bool) -> Result<Vec<Worker>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM autonomy_workers WHERE account = ?1 AND (?2 = 1 OR state <> 'disposed') ORDER BY id DESC LIMIT 200"
        ))?;
        let rows = statement.query_map(params![account, with_disposed as i64], worker_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Takes the oldest `created` worker that has not expired, as `running`.
    pub fn autonomy_worker_take(&self, account: &str, owner: Option<(u32, u64)>, now: i64) -> Result<Option<Worker>> {
        let id: Option<i64> = self
            .conn()
            .query_row(
                "SELECT id FROM autonomy_workers WHERE account = ?1 AND state = 'created' AND ttl_until > ?2 ORDER BY id LIMIT 1",
                params![account, now],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = id else { return Ok(None) };
        self.conn().execute(
            "UPDATE autonomy_workers SET state = 'running', started_at = ?2, last_event_at = ?2, owner_pid = ?3, owner_start = ?4 WHERE id = ?1",
            params![id, now, owner.map(|(pid, _)| pid as i64), owner.map(|(_, start)| start as i64)],
        )?;
        self.autonomy_worker(account, id)
    }

    /// Starts one `created` worker that has not expired: it becomes `running`.
    pub fn autonomy_worker_start(&self, account: &str, id: i64, owner: Option<(u32, u64)>, now: i64) -> Result<Option<Worker>> {
        let changed = self.conn().execute(
            "UPDATE autonomy_workers SET state = 'running', started_at = ?3, last_event_at = ?3, owner_pid = ?4, owner_start = ?5
             WHERE id = ?1 AND account = ?2 AND state = 'created' AND ttl_until > ?3",
            params![id, account, now, owner.map(|(pid, _)| pid as i64), owner.map(|(_, start)| start as i64)],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.autonomy_worker(account, id)
    }

    /// Heartbeat of a running worker.
    pub fn autonomy_worker_touch(&self, id: i64, bot_run_id: Option<i64>, last_event_at: i64, input_tokens: u64, output_tokens: u64) -> Result<()> {
        self.conn().execute(
            "UPDATE autonomy_workers SET last_event_at = max(COALESCE(last_event_at, 0), ?2), input_tokens = ?3, output_tokens = ?4,
                    bot_run_id = COALESCE(?5, bot_run_id)
             WHERE id = ?1 AND state = 'running'",
            params![id, last_event_at, input_tokens as i64, output_tokens as i64, bot_run_id],
        )?;
        Ok(())
    }

    /// Records the result: the worker is `reported`. False when it was already reported or disposed.
    pub fn autonomy_worker_report(&self, id: i64, outcome: &str, result: &str, now: i64) -> Result<bool> {
        let result: String = result.chars().take(4000).collect();
        Ok(self.conn().execute(
            "UPDATE autonomy_workers SET state = 'reported', outcome = ?2, result = ?3, finished_at = ?4 WHERE id = ?1 AND state IN ('created', 'running')",
            params![id, outcome, result, now],
        )? == 1)
    }

    /// The scratch workspace and the profile are gone: the worker is `disposed`.
    pub fn autonomy_worker_dispose(&self, id: i64, now: i64) -> Result<bool> {
        Ok(self.conn().execute("UPDATE autonomy_workers SET state = 'disposed', disposed_at = ?2 WHERE id = ?1 AND state = 'reported'", params![id, now])? == 1)
    }

    /// Workers that are over their time to live or their wall clock, and still not reported.
    pub fn autonomy_workers_expired(&self, account: &str, now: i64) -> Result<Vec<Worker>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM autonomy_workers WHERE account = ?1
               AND ((state IN ('created', 'running') AND ttl_until <= ?2)
                    OR (state = 'running' AND started_at + wall_secs <= ?2))"
        ))?;
        let rows = statement.query_map(params![account, now], worker_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Workers that were reported and whose workspace is still to be deleted.
    pub fn autonomy_workers_to_dispose(&self, account: &str) -> Result<Vec<Worker>> {
        let mut statement = self.conn().prepare(&format!("SELECT {COLUMNS} FROM autonomy_workers WHERE account = ?1 AND state = 'reported'"))?;
        let rows = statement.query_map(params![account], worker_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Asks for a worker to stop. A worker that never started is reported at once; a running one
    /// is marked, and the engine stops it on its next beat.
    pub fn autonomy_worker_cancel(&self, account: &str, id: i64, now: i64) -> Result<bool> {
        let created = self.conn().execute(
            "UPDATE autonomy_workers SET state = 'reported', outcome = 'cancelled', finished_at = ?3 WHERE id = ?1 AND account = ?2 AND state = 'created'",
            params![id, account, now],
        )?;
        if created == 1 {
            return Ok(true);
        }
        Ok(self.conn().execute(
            "UPDATE autonomy_workers SET outcome = 'cancel_requested' WHERE id = ?1 AND account = ?2 AND state = 'running'",
            params![id, account],
        )? == 1)
    }

    /// The last answer of the bot in a run: what a worker reports.
    pub fn autonomy_bot_run_text(&self, account: &str, run: i64) -> Result<String> {
        Ok(self
            .conn()
            .query_row(
                "SELECT content FROM bot_messages WHERE account = ?1 AND run_id = ?2 AND role = 'assistant' ORDER BY id DESC LIMIT 1",
                params![account, run],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    /// The running workers.
    pub fn autonomy_workers_running(&self, account: &str) -> Result<Vec<Worker>> {
        let mut statement = self.conn().prepare(&format!("SELECT {COLUMNS} FROM autonomy_workers WHERE account = ?1 AND state = 'running'"))?;
        let rows = statement.query_map(params![account], worker_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "alice";

    fn tree() -> Tree {
        [("root", None), ("team", Some("root")), ("dev", Some("team")), ("ops", Some("team")), ("island", None)]
            .iter()
            .map(|(name, parent)| (name.to_string(), parent.map(str::to_string)))
            .collect()
    }

    fn request(creator: &str, space: &str) -> SpawnRequest {
        SpawnRequest {
            creator: creator.into(),
            creator_worker: None,
            space: space.into(),
            ticket: Some("t1".into()),
            task: "Read the log and report".into(),
            max_tokens: Some(1000),
            max_cost_micro: None,
            wall_secs: 120,
            ttl_secs: 600,
            tools: None,
            harness: None,
            model: None,
            roles: Vec::new(),
        }
    }

    fn context<'a>(tree: &'a Tree, mode: Option<Mode>, tools: &'a [String], known: &'a [String]) -> SpawnContext<'a> {
        SpawnContext { tree, creator_mode: mode, creator_tools: tools, folder_harness: Some(("demo".into(), None)), known_harnesses: known, limits: WorkerLimits::default(), roles: &NoRoles }
    }

    #[test]
    fn a_manager_creates_a_worker_inside_its_perimeter_with_the_folder_binding() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let grants = vec!["Read".to_string(), "Bash".to_string()];
        let ctx = context(&t, Some(Mode::Plan), &grants, &[]);
        let worker = store.autonomy_worker_spawn(A, &request("team", "dev"), &ctx, 100).unwrap();
        assert_eq!((worker.state.as_str(), worker.harness.as_str(), worker.depth, worker.ttl_until), ("created", "demo", 1, 700));
        assert_eq!(worker.tools, grants, "the tools default to the grants of the creator");
        // Outside the perimeter, even in the same account.
        for space in ["island", "root", "nowhere"] {
            assert!(store.autonomy_worker_spawn(A, &request("team", space), &ctx, 100).is_err(), "{space}");
        }
        // The owner is not bound by a perimeter.
        let owner_ctx = context(&t, None, &[], &[]);
        assert!(store.autonomy_worker_spawn(A, &request("owner", "island"), &owner_ctx, 100).is_ok());
    }

    #[test]
    fn only_a_manager_creates_workers_and_no_worker_creates_workers() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        for mode in [Mode::Exec, Mode::Hybrid] {
            let ctx = context(&t, Some(mode), &[], &[]);
            assert!(store.autonomy_worker_spawn(A, &request("dev", "dev"), &ctx, 1).unwrap_err().to_string().contains("only a manager"));
        }
        let ctx = context(&t, Some(Mode::Plan), &[], &[]);
        let first = store.autonomy_worker_spawn(A, &request("team", "dev"), &ctx, 1).unwrap();
        let mut nested = request("team", "dev");
        nested.creator_worker = Some(first.id);
        assert!(store.autonomy_worker_spawn(A, &nested, &ctx, 2).unwrap_err().to_string().contains("does not create workers"));
        // The depth is a setting.
        let mut deeper = context(&t, Some(Mode::Plan), &[], &[]);
        deeper.limits.max_depth = 2;
        assert_eq!(store.autonomy_worker_spawn(A, &nested, &deeper, 3).unwrap().depth, 2);
    }

    #[test]
    fn budgets_are_required_bounded_and_never_wider_than_the_pool_of_the_creator() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let ctx = context(&t, Some(Mode::Plan), &[], &[]);
        let mut req = request("team", "dev");
        req.max_tokens = None;
        assert!(store.autonomy_worker_spawn(A, &req, &ctx, 1).unwrap_err().to_string().contains("needs a budget"));
        for (tokens, wall, ttl) in [(Some(0), 120, 600), (Some(3_000_000), 120, 600), (Some(10), 5, 600), (Some(10), 99_999, 600), (Some(10), 120, 5), (Some(10), 120, 999_999)] {
            let mut req = request("team", "dev");
            req.max_tokens = tokens;
            req.wall_secs = wall;
            req.ttl_secs = ttl;
            assert!(store.autonomy_worker_spawn(A, &req, &ctx, 1).is_err(), "{tokens:?} {wall} {ttl}");
        }
        // The pool of the manager holds 1000 tokens for the day; 400 are spent.
        store.autonomy_budget_set(A, &t, &super::super::budgets::Author::Owner(A.into()), "team", Period::Day, Some(1000), None, 80, 1_700_000_000).unwrap();
        store.autonomy_ledger_add(A, None, None, Some("dev"), "demo", "", 400, 0, 1_700_000_000).unwrap();
        let mut wide = request("team", "dev");
        wide.max_tokens = Some(700);
        assert!(store.autonomy_worker_spawn(A, &wide, &ctx, 1_700_000_001).unwrap_err().to_string().contains("still holds"));
        wide.max_tokens = Some(600);
        assert!(store.autonomy_worker_spawn(A, &wide, &ctx, 1_700_000_001).is_ok());
    }

    #[test]
    fn tools_can_only_be_a_subset_of_the_grants_of_the_creator() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let grants = vec!["Read".to_string(), "Grep".to_string()];
        let ctx = context(&t, Some(Mode::Plan), &grants, &[]);
        let mut req = request("team", "dev");
        req.tools = Some(vec!["Read".into()]);
        assert_eq!(store.autonomy_worker_spawn(A, &req, &ctx, 1).unwrap().tools, ["Read"]);
        req.tools = Some(vec!["Read".into(), "Bash".into()]);
        assert!(store.autonomy_worker_spawn(A, &req, &ctx, 1).unwrap_err().to_string().contains("not among the grants"));
    }

    #[test]
    fn the_harness_defaults_to_the_folder_binding_and_an_unknown_one_is_refused() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let known = vec!["pi".to_string()];
        let ctx = context(&t, Some(Mode::Plan), &[], &known);
        let mut req = request("team", "dev");
        req.harness = Some("pi".into());
        req.model = Some("small".into());
        let worker = store.autonomy_worker_spawn(A, &req, &ctx, 1).unwrap();
        assert_eq!((worker.harness.as_str(), worker.model.as_deref()), ("pi", Some("small")));
        req.harness = Some("rogue".into());
        assert!(store.autonomy_worker_spawn(A, &req, &ctx, 1).is_err());
        let mut unbound = context(&t, Some(Mode::Plan), &[], &known);
        unbound.folder_harness = None;
        assert!(store.autonomy_worker_spawn(A, &request("team", "dev"), &unbound, 1).unwrap_err().to_string().contains("no harness"));
    }

    struct Fake;

    impl RoleResolver for Fake {
        fn tool_ceiling(&self, role: &str) -> Option<Vec<String>> {
            match role {
                "reader" => Some(vec!["Read".into()]),
                "developer" => Some(vec!["Read".into(), "Bash".into(), "Edit".into()]),
                _ => None,
            }
        }

        fn instructions(&self, roles: &[String]) -> String {
            roles.join("+")
        }
    }

    #[test]
    fn a_worker_may_wear_roles_that_are_not_wider_than_the_grants_of_its_creator() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let grants = vec!["Read".to_string(), "Grep".to_string()];
        let mut ctx = context(&t, Some(Mode::Plan), &grants, &[]);
        ctx.roles = &Fake;
        let mut req = request("team", "dev");
        req.roles = vec!["reader".into()];
        let worker = store.autonomy_worker_spawn(A, &req, &ctx, 1).unwrap();
        assert_eq!(worker.roles, ["reader"]);
        req.roles = vec!["developer".into()];
        assert!(store.autonomy_worker_spawn(A, &req, &ctx, 1).unwrap_err().to_string().contains("not among the grants"));
        req.roles = vec!["ghost".into()];
        assert!(store.autonomy_worker_spawn(A, &req, &ctx, 1).unwrap_err().to_string().contains("not available"));
        // With no resolver installed, no role is available.
        let none = context(&t, Some(Mode::Plan), &grants, &[]);
        assert!(store.autonomy_worker_spawn(A, &req, &none, 1).is_err());
        assert_eq!(Fake.instructions(&["reader".into(), "developer".into()]), "reader+developer");
    }

    #[test]
    fn live_workers_are_capped_per_manager_and_per_domain() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let ctx = context(&t, Some(Mode::Plan), &[], &[]);
        for _ in 0..3 {
            store.autonomy_worker_spawn(A, &request("team", "dev"), &ctx, 1).unwrap();
        }
        assert!(store.autonomy_worker_spawn(A, &request("team", "ops"), &ctx, 1).unwrap_err().to_string().contains("already has 3 live workers"));
        // Another manager of the same domain: the domain cap of six.
        for _ in 0..3 {
            store.autonomy_worker_spawn(A, &request("root", "ops"), &ctx, 1).unwrap();
        }
        assert!(store.autonomy_worker_spawn(A, &request("root", "ops"), &ctx, 1).is_err());
        // Another domain is free; a finished worker frees a place.
        assert!(store.autonomy_worker_spawn(A, &request("island", "island"), &ctx, 1).is_ok());
        let first = store.autonomy_workers(A, false).unwrap().pop().unwrap();
        store.autonomy_worker_report(first.id, "done", "ok", 2).unwrap();
        assert!(store.autonomy_worker_spawn(A, &request("team", "dev"), &ctx, 3).is_ok());
    }

    #[test]
    fn the_life_of_a_worker_and_its_expiry() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let ctx = context(&t, Some(Mode::Plan), &[], &[]);
        let worker = store.autonomy_worker_spawn(A, &request("team", "dev"), &ctx, 100).unwrap();
        let taken = store.autonomy_worker_take(A, Some((1, 2)), 110).unwrap().unwrap();
        assert_eq!((taken.state.as_str(), taken.started_at, taken.owner_pid), ("running", Some(110), Some(1)));
        assert!(store.autonomy_worker_take(A, None, 111).unwrap().is_none());
        store.autonomy_worker_touch(worker.id, Some(5), 120, 10, 20).unwrap();
        assert!(store.autonomy_workers_expired(A, 200).unwrap().is_empty());
        // Wall clock: 120 seconds from the start.
        assert_eq!(store.autonomy_workers_expired(A, 230).unwrap().len(), 1);
        assert!(store.autonomy_worker_report(worker.id, "done", "all fine", 240).unwrap());
        assert!(!store.autonomy_worker_report(worker.id, "late", "again", 250).unwrap());
        assert_eq!(store.autonomy_workers_to_dispose(A).unwrap().len(), 1);
        assert!(store.autonomy_worker_dispose(worker.id, 260).unwrap());
        assert!(store.autonomy_workers(A, false).unwrap().is_empty());
        assert_eq!(store.autonomy_workers(A, true).unwrap()[0].result, "all fine");
        // A worker nobody took before its time to live is expired too.
        let late = store.autonomy_worker_spawn(A, &request("team", "dev"), &ctx, 1000).unwrap();
        assert!(store.autonomy_worker_take(A, None, 1000 + 601).unwrap().is_none());
        assert_eq!(store.autonomy_workers_expired(A, 1000 + 601).unwrap()[0].id, late.id);
    }
}
