// SPDX-License-Identifier: AGPL-3.0-only
//! Hierarchical budgets: each folder holds a **pool** (tokens and cost, per day and per week)
//! that its parent allocated to it. A manager (a plan bot) holds a pool and allocates parts of it
//! to its sub-folders; its disposable workers spend inside it.
//!
//! Rules, kept by the server whoever asks:
//!
//! - The allocations to the children of a folder never add up to more than its own pool, and a
//!   child never gets more than its parent holds. A pool cannot be lowered under what is already
//!   allocated below it.
//! - Spending is counted in the pool of the folder and of every folder above it: the spend of a
//!   worker or of a sub-folder is in its manager's pool. A hard stop at the cap and a soft
//!   slowdown near it apply to the folder and its subtree only: a sibling is not touched.
//! - A manager may `set`, `pause` and `slow` its direct children. The owner and the Veilleur may
//!   change any allocation. Every change is a line of the journal with its author.
//! - The root pool comes from the account caps: when a root folder has no pool of its own, the
//!   global cap of the period (`autonomy_limits`, scope `global`) is what it holds.
//! - An unset pool means "no allocation": the folder is then limited by the pools above it.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::store::Store;

use super::pacing::{cost_micro, evaluate, worst, LiveUsage, Limit, Pace, Period, Usage};

/// The tree of folders: `space -> parent`.
pub type Tree = BTreeMap<String, Option<String>>;

/// Who changes a budget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Author {
    Owner(String),
    Veilleur,
    /// A manager bot, by its folder.
    Manager(String),
}

impl Author {
    pub fn name(&self) -> String {
        match self {
            Author::Owner(name) => format!("owner {name}"),
            Author::Veilleur => "the Veilleur".into(),
            Author::Manager(space) => format!("manager {space}"),
        }
    }
}

/// A pool for one period.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pool {
    pub max_tokens: Option<u64>,
    pub max_cost_micro: Option<u64>,
    pub soft_percent: u32,
}

fn parent_of<'a>(tree: &'a Tree, space: &str) -> Option<&'a str> {
    tree.get(space)?.as_deref().filter(|parent| *parent != space && tree.contains_key(*parent))
}

/// The folder and every folder below it.
pub fn subtree(tree: &Tree, root: &str) -> Vec<String> {
    let mut out = vec![root.to_string()];
    let mut next = 0;
    while next < out.len() {
        let current = out[next].clone();
        out.extend(tree.keys().filter(|space| parent_of(tree, space) == Some(current.as_str())).cloned());
        next += 1;
    }
    out
}

/// The folder and every folder above it, nearest first.
pub fn chain(tree: &Tree, space: &str) -> Vec<String> {
    let mut out = vec![space.to_string()];
    while let Some(parent) = parent_of(tree, out.last().unwrap()) {
        if out.iter().any(|known| known == parent) {
            break;
        }
        out.push(parent.to_string());
    }
    out
}

fn children_of(tree: &Tree, space: &str) -> Vec<String> {
    tree.keys().filter(|child| parent_of(tree, child) == Some(space)).cloned().collect()
}

impl Store {
    /// The pool a parent allocated to a folder for a period, if any.
    pub fn autonomy_pool(&self, account: &str, space: &str, period: Period) -> Result<Option<Pool>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT max_tokens, max_cost_micro, soft_percent FROM autonomy_pools WHERE account = ?1 AND space = ?2 AND period = ?3",
                params![account, space, period.as_str()],
                |row| {
                    Ok(Pool {
                        max_tokens: row.get::<_, Option<i64>>(0)?.map(|v| v as u64),
                        max_cost_micro: row.get::<_, Option<i64>>(1)?.map(|v| v as u64),
                        soft_percent: row.get::<_, i64>(2)? as u32,
                    })
                },
            )
            .optional()?)
    }

    /// What a folder holds: its pool, or for a root without one the global cap of the period.
    pub fn autonomy_pool_held(&self, account: &str, tree: &Tree, space: &str, period: Period) -> Result<Option<Pool>> {
        if let Some(pool) = self.autonomy_pool(account, space, period)? {
            return Ok(Some(pool));
        }
        if parent_of(tree, space).is_none() {
            let global = self.autonomy_limits(account)?.into_iter().find(|l| l.scope == "global" && l.period == period);
            return Ok(global.map(|l| Pool { max_tokens: l.max_tokens, max_cost_micro: l.max_cost_micro, soft_percent: l.soft_percent }));
        }
        Ok(None)
    }

    /// Sets (both maxima `None` removes) the pool of a folder. `author` decides who may.
    #[allow(clippy::too_many_arguments)]
    pub fn autonomy_budget_set(
        &self,
        account: &str,
        tree: &Tree,
        author: &Author,
        space: &str,
        period: Period,
        max_tokens: Option<u64>,
        max_cost_micro: Option<u64>,
        soft_percent: u32,
        now: i64,
    ) -> Result<()> {
        let bad = |message: &str| Error::Invalid(message.to_string());
        if !tree.contains_key(space) {
            return Err(Error::NotFound("folder".into()));
        }
        let parent = parent_of(tree, space);
        if let Author::Manager(manager) = author {
            if parent != Some(manager.as_str()) {
                return Err(bad("a manager allocates to its own sub-folders only"));
            }
        }
        // A child never gets more than the parent holds, and the allocations never add up to more.
        if let Some(parent) = parent {
            if let Some(held) = self.autonomy_pool_held(account, tree, parent, period)? {
                let siblings: Vec<String> = children_of(tree, parent).into_iter().filter(|s| s != space).collect();
                let (mut tokens, mut cost) = (0u64, 0u64);
                for sibling in &siblings {
                    if let Some(pool) = self.autonomy_pool(account, sibling, period)? {
                        tokens += pool.max_tokens.unwrap_or(0);
                        cost += pool.max_cost_micro.unwrap_or(0);
                    }
                }
                for (name, asked, cap, others) in [("tokens", max_tokens, held.max_tokens, tokens), ("cost", max_cost_micro, held.max_cost_micro, cost)] {
                    let (Some(asked), Some(cap)) = (asked, cap) else { continue };
                    if asked > cap {
                        return Err(Error::Invalid(format!("the {name} asked for are more than {parent} holds")));
                    }
                    if asked + others > cap {
                        return Err(Error::Invalid(format!("the allocations of the {name} below {parent} would add up to more than its pool")));
                    }
                }
            }
        }
        // A pool cannot be lowered under what is allocated below it.
        let below: Vec<String> = children_of(tree, space);
        for (name, new, column) in [("tokens", max_tokens, "max_tokens"), ("cost", max_cost_micro, "max_cost_micro")] {
            let Some(new) = new else { continue };
            let mut sum = 0u64;
            for child in &below {
                let value: Option<i64> = self
                    .conn()
                    .query_row(
                        &format!("SELECT {column} FROM autonomy_pools WHERE account = ?1 AND space = ?2 AND period = ?3"),
                        params![account, child, period.as_str()],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten();
                sum += value.unwrap_or(0) as u64;
            }
            if sum > new {
                return Err(Error::Invalid(format!("{space} has already allocated more {name} than that to its sub-folders")));
            }
        }
        if max_tokens.is_none() && max_cost_micro.is_none() {
            self.conn().execute(
                "DELETE FROM autonomy_pools WHERE account = ?1 AND space = ?2 AND period = ?3",
                params![account, space, period.as_str()],
            )?;
        } else {
            self.conn().execute(
                "INSERT INTO autonomy_pools (account, space, period, max_tokens, max_cost_micro, soft_percent) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(account, space, period) DO UPDATE SET max_tokens = excluded.max_tokens,
                    max_cost_micro = excluded.max_cost_micro, soft_percent = excluded.soft_percent",
                params![
                    account,
                    space,
                    period.as_str(),
                    max_tokens.map(|v| v.min(i64::MAX as u64) as i64),
                    max_cost_micro.map(|v| v.min(i64::MAX as u64) as i64),
                    soft_percent.clamp(1, 100)
                ],
            )?;
        }
        self.autonomy_journal(
            account,
            now,
            "budget",
            space,
            &format!(
                "{} set the {} pool of {space}: tokens {}, cost {}.",
                author.name(),
                period.as_str(),
                max_tokens.map_or("none".to_string(), |v| v.to_string()),
                max_cost_micro.map_or("none".to_string(), |v| format!("{}", v as f64 / 1e6))
            ),
        )
    }

    /// Pauses or slows (or frees) a folder and its subtree. `None` leaves a flag as it is.
    pub fn autonomy_budget_flag(&self, account: &str, tree: &Tree, author: &Author, space: &str, paused: Option<bool>, slow: Option<bool>, now: i64) -> Result<()> {
        if !tree.contains_key(space) {
            return Err(Error::NotFound("folder".into()));
        }
        if let Author::Manager(manager) = author {
            if parent_of(tree, space) != Some(manager.as_str()) {
                return Err(Error::Invalid("a manager pauses or slows its own sub-folders only".into()));
            }
        }
        self.conn().execute(
            "INSERT OR IGNORE INTO autonomy_pool_flags (account, space) VALUES (?1, ?2)",
            params![account, space],
        )?;
        if let Some(paused) = paused {
            self.conn().execute("UPDATE autonomy_pool_flags SET paused = ?3 WHERE account = ?1 AND space = ?2", params![account, space, paused as i64])?;
        }
        if let Some(slow) = slow {
            self.conn().execute("UPDATE autonomy_pool_flags SET slow = ?3 WHERE account = ?1 AND space = ?2", params![account, space, slow as i64])?;
        }
        self.conn().execute(
            "UPDATE autonomy_pool_flags SET updated_by = ?3, updated_at = ?4 WHERE account = ?1 AND space = ?2",
            params![account, space, author.name(), now],
        )?;
        let (p, s) = self.autonomy_flags(account, space)?;
        self.autonomy_journal(account, now, "budget", space, &format!("{} set {space}: paused {p}, slowed {s}.", author.name()))
    }

    /// `(paused, slow)` of a folder.
    pub fn autonomy_flags(&self, account: &str, space: &str) -> Result<(bool, bool)> {
        Ok(self
            .conn()
            .query_row(
                "SELECT paused, slow FROM autonomy_pool_flags WHERE account = ?1 AND space = ?2",
                params![account, space],
                |row| Ok((row.get::<_, i64>(0)? == 1, row.get::<_, i64>(1)? == 1)),
            )
            .optional()?
            .unwrap_or((false, false)))
    }

    /// What the subtree of a folder spent in the window of `period` (ledger and live runs).
    pub fn autonomy_subtree_usage(&self, account: &str, tree: &Tree, space: &str, period: Period, now: i64, live: &[LiveUsage]) -> Result<Usage> {
        let spaces = subtree(tree, space);
        let list = serde_json::to_string(&spaces)?;
        let (tokens, cost, unpriced): (i64, i64, i64) = self.conn().query_row(
            "SELECT COALESCE(SUM(input_tokens + output_tokens), 0), COALESCE(SUM(cost_micro), 0),
                    COALESCE(SUM(cost_micro IS NULL AND input_tokens + output_tokens > 0), 0)
             FROM autonomy_ledger WHERE account = ?1 AND at >= ?2 AND space IN (SELECT value FROM json_each(?3))",
            params![account, period.start(now), list],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let mut usage = Usage { tokens: tokens as u64, cost_micro: cost as u64, priced: unpriced == 0 };
        for run in live.iter().filter(|run| spaces.contains(&run.space)) {
            usage.tokens += run.input_tokens + run.output_tokens;
            match self.autonomy_rate(account, &run.harness)? {
                Some((i, o)) => usage.cost_micro += cost_micro(run.input_tokens, run.output_tokens, i, o),
                None if run.input_tokens + run.output_tokens > 0 => usage.priced = false,
                None => {}
            }
        }
        Ok(usage)
    }

    /// The decision for a folder, from its pool and the pools above it. Only the subtree of the
    /// folder that is over its cap is stopped.
    pub fn autonomy_budget_pace(&self, account: &str, tree: &Tree, space: &str, now: i64, live: &[LiveUsage]) -> Result<Pace> {
        let mut paces = Vec::new();
        for holder in chain(tree, space) {
            let (paused, slow) = self.autonomy_flags(account, &holder)?;
            if paused {
                paces.push(Pace::Stop { reason: format!("{holder} is paused by its manager"), until: None });
            }
            if slow {
                paces.push(Pace::Slow { reason: format!("{holder} is slowed by its manager"), gap_secs: super::pacing::SLOW_GAP_SECS });
            }
            for period in [Period::Day, Period::Week] {
                // The global cap of a root is enforced by the account caps themselves.
                let Some(pool) = self.autonomy_pool(account, &holder, period)? else { continue };
                let limit = Limit {
                    scope: "pool".into(),
                    key: holder.clone(),
                    period,
                    max_tokens: pool.max_tokens,
                    max_cost_micro: pool.max_cost_micro,
                    soft_percent: pool.soft_percent,
                };
                let usage = self.autonomy_subtree_usage(account, tree, &holder, period, now, live)?;
                paces.push(evaluate(&limit, &usage, now));
            }
        }
        Ok(worst(paces))
    }

    /// The tree of pools with what was spent and what is left, for the API and the manager tools.
    pub fn autonomy_budget_tree(&self, account: &str, tree: &Tree, root: Option<&str>, now: i64) -> Result<Value> {
        let node = |space: &str| -> Result<Value> { self.budget_node(account, tree, space, now) };
        match root {
            Some(root) => node(root),
            None => {
                let roots: Vec<&String> = tree.keys().filter(|space| parent_of(tree, space).is_none()).collect();
                Ok(json!({ "budgets": roots.into_iter().map(|space| node(space)).collect::<Result<Vec<_>>>()? }))
            }
        }
    }

    fn budget_node(&self, account: &str, tree: &Tree, space: &str, now: i64) -> Result<Value> {
        let mut pools = serde_json::Map::new();
        for period in [Period::Day, Period::Week] {
            let held = self.autonomy_pool_held(account, tree, space, period)?;
            let usage = self.autonomy_subtree_usage(account, tree, space, period, now, &[])?;
            let (mut alloc_tokens, mut alloc_cost) = (0u64, 0u64);
            for child in children_of(tree, space) {
                if let Some(pool) = self.autonomy_pool(account, &child, period)? {
                    alloc_tokens += pool.max_tokens.unwrap_or(0);
                    alloc_cost += pool.max_cost_micro.unwrap_or(0);
                }
            }
            pools.insert(
                period.as_str().to_string(),
                json!({
                    "max_tokens": held.and_then(|p| p.max_tokens),
                    "max_cost": held.and_then(|p| p.max_cost_micro).map(|v| v as f64 / 1e6),
                    "soft_percent": held.map(|p| p.soft_percent),
                    "from": if self.autonomy_pool(account, space, period)?.is_some() { "allocation" } else if held.is_some() { "account cap" } else { "none" },
                    "spent_tokens": usage.tokens,
                    "spent_cost": usage.cost_micro as f64 / 1e6,
                    "cost_complete": usage.priced,
                    "remaining_tokens": held.and_then(|p| p.max_tokens).map(|max| max.saturating_sub(usage.tokens)),
                    "remaining_cost": held.and_then(|p| p.max_cost_micro).map(|max| max.saturating_sub(usage.cost_micro) as f64 / 1e6),
                    "allocated_tokens": alloc_tokens,
                    "allocated_cost": alloc_cost as f64 / 1e6,
                }),
            );
        }
        let (paused, slow) = self.autonomy_flags(account, space)?;
        let children = children_of(tree, space).iter().map(|child| self.budget_node(account, tree, child, now)).collect::<Result<Vec<_>>>()?;
        Ok(json!({ "space": space, "pools": pools, "paused": paused, "slow": slow, "children": children }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Tree {
        [("root", None), ("team", Some("root")), ("dev", Some("team")), ("ops", Some("team")), ("other", Some("root"))]
            .iter()
            .map(|(name, parent)| (name.to_string(), parent.map(str::to_string)))
            .collect()
    }

    const A: &str = "alice";
    const DAY: Period = Period::Day;
    const OWNER: fn() -> Author = || Author::Owner(A.into());

    fn set(store: &Store, author: &Author, space: &str, tokens: Option<u64>) -> Result<()> {
        store.autonomy_budget_set(A, &tree(), author, space, DAY, tokens, None, 80, 1_000)
    }

    #[test]
    fn subtree_and_chain_follow_the_tree() {
        let t = tree();
        let mut below = subtree(&t, "team");
        below.sort();
        assert_eq!(below, ["dev", "ops", "team"]);
        assert_eq!(chain(&t, "dev"), ["dev", "team", "root"]);
        assert_eq!(chain(&t, "root"), ["root"]);
    }

    #[test]
    fn a_child_never_gets_more_than_the_parent_holds_and_allocations_never_add_up_to_more() {
        let store = Store::in_memory().unwrap();
        set(&store, &OWNER(), "team", Some(1000)).unwrap();
        let manager = Author::Manager("team".into());
        set(&store, &manager, "dev", Some(600)).unwrap();
        // Above the pool of the manager: refused. So is a sum above it.
        assert!(set(&store, &manager, "ops", Some(1001)).is_err());
        assert!(set(&store, &manager, "ops", Some(401)).is_err());
        set(&store, &manager, "ops", Some(400)).unwrap();
        // Moving an allocation: lower one, raise the other.
        set(&store, &manager, "dev", Some(300)).unwrap();
        set(&store, &manager, "ops", Some(700)).unwrap();
        // The pool of the manager cannot go under what it allocated.
        assert!(set(&store, &OWNER(), "team", Some(900)).is_err());
        set(&store, &OWNER(), "team", Some(1000)).unwrap();
        // A manager allocates to its own children only; the owner and the Veilleur to any folder.
        assert!(set(&store, &manager, "other", Some(10)).is_err());
        assert!(set(&store, &Author::Manager("root".into()), "dev", Some(10)).is_err());
        set(&store, &Author::Veilleur, "other", Some(10)).unwrap();
        assert!(store.autonomy_budget_set(A, &tree(), &manager, "nowhere", DAY, Some(1), None, 80, 1).is_err());
        let journal = store.autonomy_journal_tail(A, 50).unwrap();
        assert!(journal.iter().any(|l| l.3.contains("manager team set the day pool of dev")));
        assert!(journal.iter().any(|l| l.3.contains("the Veilleur set")));
    }

    #[test]
    fn the_root_pool_comes_from_the_account_caps() {
        let store = Store::in_memory().unwrap();
        store.autonomy_limit_set(A, "global", "", DAY, Some(5_000), None, 80).unwrap();
        let held = store.autonomy_pool_held(A, &tree(), "root", DAY).unwrap().unwrap();
        assert_eq!(held.max_tokens, Some(5_000));
        // So a child of the root cannot be given more than the account holds.
        assert!(store.autonomy_budget_set(A, &tree(), &OWNER(), "team", DAY, Some(6_000), None, 80, 1).is_err());
        store.autonomy_budget_set(A, &tree(), &OWNER(), "team", DAY, Some(4_000), None, 80, 1).unwrap();
        assert!(store.autonomy_budget_set(A, &tree(), &OWNER(), "other", DAY, Some(1_500), None, 80, 1).is_err());
        assert!(store.autonomy_pool_held(A, &tree(), "dev", DAY).unwrap().is_none());
    }

    fn spend(store: &Store, space: &str, tokens: u64, at: i64) {
        store.autonomy_ledger_add(A, None, None, Some(space), "demo", "", tokens, 0, at).unwrap();
    }

    #[test]
    fn spending_counts_up_the_chain_and_a_hard_stop_halts_the_right_subtree_only() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let now = 1_700_000_000;
        set_at(&store, "team", 1000, now);
        set_at(&store, "dev", 400, now);
        set_at(&store, "ops", 600, now);
        // A worker of dev spends 400: dev is at its cap; team has 600 left; ops is free.
        spend(&store, "dev", 400, now);
        let pace = |space: &str| store.autonomy_budget_pace(A, &t, space, now, &[]).unwrap();
        assert!(pace("dev").is_stop());
        assert_eq!(pace("ops"), Pace::Go);
        assert_eq!(pace("other"), Pace::Go);
        // The spend of dev is in the pool of its manager.
        let used = store.autonomy_subtree_usage(A, &t, "team", DAY, now, &[]).unwrap();
        assert_eq!(used.tokens, 400);
        // Ops spends until the manager's pool is the one that is full: the whole team stops, root and other do not.
        spend(&store, "ops", 600, now);
        assert!(pace("team").is_stop() && pace("dev").is_stop() && pace("ops").is_stop());
        assert_eq!(pace("other"), Pace::Go);
        assert_eq!(pace("root"), Pace::Go);
        // Near the cap it slows down: 80 percent of the pool of ops.
        let store = Store::in_memory().unwrap();
        set_at(&store, "ops", 1000, now);
        spend(&store, "ops", 800, now);
        assert!(matches!(store.autonomy_budget_pace(A, &t, "ops", now, &[]).unwrap(), Pace::Slow { .. }));
        // A running turn counts before it is in the ledger.
        let live = [LiveUsage { space: "ops".into(), harness: "demo".into(), credential: String::new(), input_tokens: 150, output_tokens: 50 }];
        assert!(store.autonomy_budget_pace(A, &t, "ops", now, &live).unwrap().is_stop());
    }

    fn set_at(store: &Store, space: &str, tokens: u64, now: i64) {
        store.autonomy_budget_set(A, &tree(), &OWNER(), space, DAY, Some(tokens), None, 80, now).unwrap();
    }

    #[test]
    fn pause_and_slow_apply_to_a_subtree_and_a_manager_may_only_touch_its_children() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let manager = Author::Manager("team".into());
        store.autonomy_budget_flag(A, &t, &manager, "dev", Some(true), None, 5).unwrap();
        assert!(store.autonomy_budget_pace(A, &t, "dev", 5, &[]).unwrap().is_stop());
        assert_eq!(store.autonomy_budget_pace(A, &t, "ops", 5, &[]).unwrap(), Pace::Go);
        store.autonomy_budget_flag(A, &t, &manager, "dev", Some(false), Some(true), 6).unwrap();
        assert!(matches!(store.autonomy_budget_pace(A, &t, "dev", 6, &[]).unwrap(), Pace::Slow { .. }));
        assert!(store.autonomy_budget_flag(A, &t, &manager, "other", Some(true), None, 7).is_err());
        // Pausing a manager's folder pauses everything under it.
        store.autonomy_budget_flag(A, &t, &Author::Veilleur, "team", Some(true), None, 8).unwrap();
        assert!(store.autonomy_budget_pace(A, &t, "ops", 8, &[]).unwrap().is_stop());
    }

    #[test]
    fn the_tree_shows_spent_and_remaining() {
        let store = Store::in_memory().unwrap();
        let t = tree();
        let now = 1_700_000_000;
        set_at(&store, "team", 1000, now);
        set_at(&store, "dev", 400, now);
        spend(&store, "dev", 100, now);
        let view = store.autonomy_budget_tree(A, &t, None, now).unwrap();
        let root = &view["budgets"][0];
        assert_eq!(root["space"], "root");
        let team = root["children"].as_array().unwrap().iter().find(|c| c["space"] == "team").unwrap();
        assert_eq!(team["pools"]["day"]["remaining_tokens"], 900);
        assert_eq!(team["pools"]["day"]["allocated_tokens"], 400);
        let dev = team["children"].as_array().unwrap().iter().find(|c| c["space"] == "dev").unwrap();
        assert_eq!((dev["pools"]["day"]["spent_tokens"].clone(), dev["pools"]["day"]["remaining_tokens"].clone()), (json!(100), json!(300)));
        assert_eq!(dev["pools"]["week"]["from"], "none");
    }
}
