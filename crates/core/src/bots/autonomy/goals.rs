// SPDX-License-Identifier: AGPL-3.0-only
//! Goals: what the owner tells the Veilleur, in plain sentences.
//!
//! A goal is a durable record. It has a **plan ticket** in the folder of the dispatcher (the
//! Veilleur). The plan ticket is an ordinary ticket: the worker loop gives it to the Veilleur,
//! whose task is to decompose the goal into tickets assigned to branches, as *child tickets of
//! the plan ticket*. So a goal needs no table of its own for its work: its tickets are the
//! descendants of its plan ticket, and its progress is rolled up from them.
//!
//! - `planning`: the plan ticket is not finished yet (open, in progress, waiting or asking the owner).
//! - `active`: the plan is finished (`needs_review` or `done`) and work remains below it.
//! - `paused`: the owner paused it. Its tickets are not started, the ones that run are not
//!   touched until they end.
//! - `done`: the plan is finished and every descendant is done (the engine sets it and closes the plan ticket).
//! - `cancelled`: closed by the owner; its tickets are not started.
//!
//! A goal may carry a **budget cap**, in the unit of the rates the owner configured (see
//! [`super::pacing`]). Spending is the estimated cost of the runs on the plan ticket and on every
//! descendant. Over the cap, the tickets of the goal are not started. A cap with unpriced usage
//! blocks too: a cap that cannot be measured is not met.

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::store::Store;
use crate::tickets::{Actor, TicketState};

/// Longest goal text, in characters.
pub const TEXT_MAX: usize = 1500;
const MAX_FOLDERS: usize = 20;
const ANCESTOR_DEPTH: usize = 12;

/// A goal as stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Goal {
    pub id: i64,
    pub text: String,
    pub owner: String,
    pub status: String,
    pub priority: i64,
    /// Target folders; empty means the Veilleur chooses.
    pub folders: Vec<String>,
    pub budget_cap_micro: Option<u64>,
    pub currency: String,
    pub plan_card: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// How far a goal is, from the tickets below its plan ticket.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub total: u32,
    pub done: u32,
    pub in_progress: u32,
    pub open: u32,
    pub waiting: u32,
    pub needs_you: u32,
    pub needs_review: u32,
    pub percent: u32,
}

/// Changes to a goal. `None` leaves a field as it is.
#[derive(Clone, Debug, Default)]
pub struct GoalPatch {
    pub text: Option<String>,
    pub priority: Option<i64>,
    pub folders: Option<Vec<String>>,
    /// `Some(None)` removes the cap.
    pub budget_cap_micro: Option<Option<u64>>,
    pub currency: Option<String>,
    /// `paused` or `active`.
    pub status: Option<String>,
}

fn clean_folders(folders: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for folder in folders {
        let folder = folder.trim();
        if folder.is_empty() || folder.len() > 80 {
            return Err(Error::Invalid("a target folder is a folder name".into()));
        }
        if !out.iter().any(|known| known == folder) {
            out.push(folder.to_string());
        }
    }
    if out.len() > MAX_FOLDERS {
        return Err(Error::Invalid(format!("at most {MAX_FOLDERS} target folders")));
    }
    Ok(out)
}

fn clean_text(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::Invalid("a goal needs a sentence".into()));
    }
    if text.chars().count() > TEXT_MAX {
        return Err(Error::Invalid(format!("a goal is at most {TEXT_MAX} characters")));
    }
    Ok(text.to_string())
}

const COLUMNS: &str = "id, text, owner, status, priority, folders, budget_cap_micro, currency, plan_card, created_at, updated_at";

fn goal_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Goal> {
    let folders: String = row.get(5)?;
    Ok(Goal {
        id: row.get(0)?,
        text: row.get(1)?,
        owner: row.get(2)?,
        status: row.get(3)?,
        priority: row.get(4)?,
        folders: serde_json::from_str(&folders).unwrap_or_default(),
        budget_cap_micro: row.get::<_, Option<i64>>(6)?.map(|v| v as u64),
        currency: row.get(7)?,
        plan_card: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

/// The body of the plan ticket: the instructions of the Veilleur for this goal.
fn plan_body(id: i64, goal: &str, folders: &[String], budget: Option<(u64, &str)>) -> String {
    let targets = if folders.is_empty() { "chosen by you".to_string() } else { folders.join(", ") };
    let budget = match budget {
        Some((micro, currency)) => format!("at most {} {currency} (estimated)", micro as f64 / 1_000_000.0),
        None => "none set".to_string(),
    };
    format!(
        "Goal {id}, in the owner's words:\n{goal}\n\nTarget folders: {targets}. Budget: {budget}.\n\n\
         You are the dispatcher. Decompose this goal into concrete tickets and hand each to the branch that fits: \
         for each one call ticket_create with parent set to THIS ticket, space set to the folder, and a clear title and body \
         that a bot of that folder can do alone. Prefer few, finished tickets over many vague ones. \
         Then leave one comment with the plan and move this ticket to `needs_review` (a plan with open tickets cannot be `done`; the engine closes it when all its tickets are done). \
         If you need the owner to decide something first, move this ticket to `needs_you` with your question."
    )
}

impl Store {
    /// Creates a goal and its plan ticket in the folder of the dispatcher.
    #[allow(clippy::too_many_arguments)]
    pub fn autonomy_goal_create(
        &self,
        account: &str,
        owner: &str,
        dispatcher: &str,
        text: &str,
        folders: &[String],
        priority: i64,
        budget: Option<(u64, &str)>,
        actor: &Actor,
        now: i64,
    ) -> Result<Goal> {
        let text = clean_text(text)?;
        let folders = clean_folders(folders)?;
        let currency = budget.map_or("EUR".to_string(), |(_, currency)| currency.trim().to_uppercase());
        if currency.is_empty() || currency.len() > 8 {
            return Err(Error::Invalid("a currency is a short code".into()));
        }
        self.conn().execute(
            "INSERT INTO autonomy_goals (account, owner, text, priority, folders, budget_cap_micro, currency, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                account,
                owner,
                text,
                priority,
                serde_json::to_string(&folders)?,
                budget.map(|(micro, _)| micro.min(i64::MAX as u64) as i64),
                currency,
                now
            ],
        )?;
        let id = self.conn().last_insert_rowid();
        let title: String = format!("Goal {id}: {}", text.chars().take(120).collect::<String>());
        let body = plan_body(id, &text, &folders, budget.map(|(micro, _)| (micro, currency.as_str())));
        let ticket = match self.ticket_create(account, &[dispatcher.to_string()], dispatcher, &title, &body, None, actor, now) {
            Ok(ticket) => ticket,
            Err(error) => {
                self.conn().execute("DELETE FROM autonomy_goals WHERE id = ?1", params![id])?;
                return Err(Error::Invalid(format!("the plan ticket could not be created in {dispatcher}: {error:?}")));
            }
        };
        self.conn().execute("UPDATE cards SET priority = ?2 WHERE id = ?1", params![ticket.id, priority])?;
        self.autonomy_ticket_set(account, &ticket.id, &super::queue::TicketFlags { kind: Some("plan".into()), ..Default::default() }, now)?;
        self.conn().execute("UPDATE autonomy_goals SET plan_card = ?2 WHERE id = ?1", params![id, ticket.id])?;
        self.autonomy_journal(account, now, "goal", &id.to_string(), &format!("Goal {id} created by {owner}; its plan ticket is in {dispatcher}."))?;
        self.autonomy_goal(account, id)?.ok_or_else(|| Error::NotFound("goal".into()))
    }

    pub fn autonomy_goal(&self, account: &str, id: i64) -> Result<Option<Goal>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {COLUMNS} FROM autonomy_goals WHERE account = ?1 AND id = ?2"), params![account, id], goal_row)
            .optional()?)
    }

    /// The goals, newest first. `open_only` leaves out the done and cancelled ones.
    pub fn autonomy_goals(&self, account: &str, open_only: bool) -> Result<Vec<Goal>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM autonomy_goals WHERE account = ?1 AND (?2 = 0 OR status NOT IN ('done', 'cancelled'))
             ORDER BY id DESC LIMIT 200"
        ))?;
        let rows = statement.query_map(params![account, open_only as i64], goal_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Changes a goal. A closed goal cannot be changed.
    pub fn autonomy_goal_update(&self, account: &str, id: i64, patch: &GoalPatch, now: i64) -> Result<Goal> {
        let goal = self.autonomy_goal(account, id)?.ok_or_else(|| Error::NotFound("goal".into()))?;
        if matches!(goal.status.as_str(), "done" | "cancelled") {
            return Err(Error::Invalid("a closed goal cannot be changed".into()));
        }
        if let Some(text) = &patch.text {
            self.conn().execute("UPDATE autonomy_goals SET text = ?2 WHERE id = ?1", params![id, clean_text(text)?])?;
        }
        if let Some(priority) = patch.priority {
            self.conn().execute("UPDATE autonomy_goals SET priority = ?2 WHERE id = ?1", params![id, priority])?;
            if let Some(card) = &goal.plan_card {
                self.conn().execute("UPDATE cards SET priority = ?2 WHERE id = ?1", params![card, priority])?;
            }
        }
        if let Some(folders) = &patch.folders {
            self.conn().execute("UPDATE autonomy_goals SET folders = ?2 WHERE id = ?1", params![id, serde_json::to_string(&clean_folders(folders)?)?])?;
        }
        if let Some(cap) = patch.budget_cap_micro {
            self.conn().execute(
                "UPDATE autonomy_goals SET budget_cap_micro = ?2 WHERE id = ?1",
                params![id, cap.map(|v| v.min(i64::MAX as u64) as i64)],
            )?;
        }
        if let Some(currency) = &patch.currency {
            let currency = currency.trim().to_uppercase();
            if currency.is_empty() || currency.len() > 8 {
                return Err(Error::Invalid("a currency is a short code".into()));
            }
            self.conn().execute("UPDATE autonomy_goals SET currency = ?2 WHERE id = ?1", params![id, currency])?;
        }
        if let Some(status) = &patch.status {
            let to = match status.as_str() {
                "paused" => "paused",
                // Resuming goes back to where the plan stands.
                "active" => "active",
                _ => return Err(Error::Invalid("a goal can be set to paused or active".into())),
            };
            self.conn().execute("UPDATE autonomy_goals SET status = ?2 WHERE id = ?1", params![id, to])?;
        }
        self.conn().execute("UPDATE autonomy_goals SET updated_at = ?2 WHERE id = ?1", params![id, now])?;
        self.autonomy_goals_refresh(account, now)?;
        self.autonomy_goal(account, id)?.ok_or_else(|| Error::NotFound("goal".into()))
    }

    /// Closes a goal as `done` or `cancelled`.
    pub fn autonomy_goal_close(&self, account: &str, id: i64, status: &str, by: &str, now: i64) -> Result<Goal> {
        if !matches!(status, "done" | "cancelled") {
            return Err(Error::Invalid("a goal closes as done or cancelled".into()));
        }
        let goal = self.autonomy_goal(account, id)?.ok_or_else(|| Error::NotFound("goal".into()))?;
        if goal.status == status {
            return Ok(goal);
        }
        self.conn().execute("UPDATE autonomy_goals SET status = ?2, updated_at = ?3 WHERE id = ?1", params![id, status, now])?;
        self.autonomy_journal(account, now, "goal", &id.to_string(), &format!("Goal {id} {status} by {by}."))?;
        self.autonomy_goal(account, id)?.ok_or_else(|| Error::NotFound("goal".into()))
    }

    /// The states of the tickets below a ticket, however deep.
    fn descendants(&self, account: &str, root: &str) -> Result<Vec<(String, TicketState)>> {
        let mut statement = self.conn().prepare(
            "WITH RECURSIVE d(id) AS (
                SELECT card_id FROM ticket_meta WHERE account = ?1 AND parent_id = ?2
                UNION
                SELECT m.card_id FROM ticket_meta m JOIN d ON m.parent_id = d.id
             )
             SELECT c.id, c.state, m.hold, c.blocked_reason FROM d
             JOIN cards c ON c.id = d.id LEFT JOIN ticket_meta m ON m.card_id = c.id
             WHERE c.retired_reason IS NULL",
        )?;
        let rows = statement
            .query_map(params![account, root], |row| {
                let state: String = row.get(1)?;
                let hold: Option<String> = row.get(2)?;
                let blocked: Option<String> = row.get(3)?;
                Ok((row.get::<_, String>(0)?, TicketState::of_card(&state, hold.as_deref(), blocked.is_some())))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The state of the plan ticket and the question it asks, if it waits for the owner.
    pub fn autonomy_goal_plan(&self, account: &str, goal: &Goal) -> Result<Option<(String, TicketState, Option<String>)>> {
        let Some(card) = &goal.plan_card else { return Ok(None) };
        Ok(self
            .conn()
            .query_row(
                "SELECT c.id, c.state, m.hold, c.blocked_reason, m.question FROM cards c
                 LEFT JOIN ticket_meta m ON m.card_id = c.id WHERE c.account = ?1 AND c.id = ?2 AND c.retired_reason IS NULL",
                params![account, card],
                |row| {
                    let state: String = row.get(1)?;
                    let hold: Option<String> = row.get(2)?;
                    let blocked: Option<String> = row.get(3)?;
                    let question: Option<String> = row.get(4)?;
                    let state = TicketState::of_card(&state, hold.as_deref(), blocked.is_some());
                    Ok((row.get::<_, String>(0)?, state, if state == TicketState::NeedsYou { question.or(blocked) } else { None }))
                },
            )
            .optional()?)
    }

    /// Progress rolled up from the tickets below the plan ticket.
    pub fn autonomy_goal_progress(&self, account: &str, goal: &Goal) -> Result<Progress> {
        let mut progress = Progress::default();
        if let Some(card) = &goal.plan_card {
            for (_, state) in self.descendants(account, card)? {
                progress.total += 1;
                match state {
                    TicketState::Done => progress.done += 1,
                    TicketState::InProgress => progress.in_progress += 1,
                    TicketState::Open => progress.open += 1,
                    TicketState::Waiting => progress.waiting += 1,
                    TicketState::NeedsYou => progress.needs_you += 1,
                    TicketState::NeedsReview => progress.needs_review += 1,
                }
            }
        }
        progress.percent = if progress.total == 0 { 0 } else { progress.done * 100 / progress.total };
        Ok(progress)
    }

    /// Estimated spending of a goal and whether every row was priced.
    pub fn autonomy_goal_spent(&self, account: &str, goal: &Goal) -> Result<(u64, bool)> {
        let Some(card) = &goal.plan_card else { return Ok((0, true)) };
        let (cost, unpriced): (i64, i64) = self.conn().query_row(
            "WITH RECURSIVE d(id) AS (
                SELECT ?2
                UNION
                SELECT m.card_id FROM ticket_meta m JOIN d ON m.parent_id = d.id
             )
             SELECT COALESCE(SUM(cost_micro), 0),
                    COALESCE(SUM(cost_micro IS NULL AND input_tokens + output_tokens > 0), 0)
             FROM autonomy_ledger WHERE account = ?1 AND card_id IN (SELECT id FROM d)",
            params![account, card],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((cost as u64, unpriced == 0))
    }

    /// The goal a ticket belongs to: its own, or that of the nearest ancestor that is a plan ticket.
    pub fn autonomy_goal_of_card(&self, account: &str, card_id: &str) -> Result<Option<Goal>> {
        let mut current = card_id.to_string();
        for _ in 0..ANCESTOR_DEPTH {
            let goal = self
                .conn()
                .query_row(
                    &format!("SELECT {COLUMNS} FROM autonomy_goals WHERE account = ?1 AND plan_card = ?2"),
                    params![account, current],
                    goal_row,
                )
                .optional()?;
            if goal.is_some() {
                return Ok(goal);
            }
            let parent: Option<String> = self
                .conn()
                .query_row("SELECT parent_id FROM ticket_meta WHERE card_id = ?1", params![current], |row| row.get(0))
                .optional()?
                .flatten();
            match parent {
                Some(parent) => current = parent,
                None => return Ok(None),
            }
        }
        Ok(None)
    }

    /// Why a ticket may not start because of its goal, and the priority the goal gives it.
    pub fn autonomy_goal_block(&self, account: &str, card_id: &str) -> Result<(Option<&'static str>, i64)> {
        let Some(goal) = self.autonomy_goal_of_card(account, card_id)? else { return Ok((None, 0)) };
        let reason = match goal.status.as_str() {
            "paused" => Some("goal_paused"),
            "cancelled" => Some("goal_cancelled"),
            _ => match goal.budget_cap_micro {
                Some(cap) => {
                    let (spent, complete) = self.autonomy_goal_spent(account, &goal)?;
                    if spent >= cap {
                        Some("goal_budget")
                    } else if !complete {
                        Some("goal_unpriced")
                    } else {
                        None
                    }
                }
                None => None,
            },
        };
        Ok((reason, goal.priority))
    }

    /// Moves goals along: `planning` becomes `active` when the plan is finished (`needs_review`
    /// or `done`), and a goal whose tickets are all done is `done`, its plan ticket closed.
    pub fn autonomy_goals_refresh(&self, account: &str, now: i64) -> Result<usize> {
        let mut changed = 0;
        for goal in self.autonomy_goals(account, true)? {
            if !matches!(goal.status.as_str(), "planning" | "active") {
                continue;
            }
            let Some((card, plan, _)) = self.autonomy_goal_plan(account, &goal)? else { continue };
            if !matches!(plan, TicketState::NeedsReview | TicketState::Done) {
                continue;
            }
            let progress = self.autonomy_goal_progress(account, &goal)?;
            let (to, line) = if progress.total == progress.done {
                ("done", format!("Goal {} is done: its plan and its {} ticket(s) are done.", goal.id, progress.total))
            } else if goal.status == "planning" {
                ("active", format!("Goal {} is planned: {} ticket(s) to do.", goal.id, progress.total - progress.done))
            } else {
                continue;
            };
            if to == "done" && plan == TicketState::NeedsReview {
                self.close_plan(account, &card, now);
            }
            self.conn().execute("UPDATE autonomy_goals SET status = ?2, updated_at = ?3 WHERE id = ?1", params![goal.id, to, now])?;
            self.autonomy_journal(account, now, "goal", &goal.id.to_string(), &line)?;
            changed += 1;
        }
        Ok(changed)
    }

    /// Closes the plan ticket of a goal that is done, as the dispatcher.
    fn close_plan(&self, account: &str, card: &str, now: i64) {
        let space: Option<String> =
            self.conn().query_row("SELECT space FROM cards WHERE id = ?1", params![card], |row| row.get(0)).optional().ok().flatten();
        let Some(space) = space else { return };
        let scope = vec![space.clone()];
        if let Ok(detail) = self.ticket_get(account, &scope, card, now) {
            let _ = self.ticket_transition(
                account,
                &scope,
                card,
                TicketState::Done,
                detail.ticket.version,
                &Actor::Bot(space),
                &crate::tickets::Extras::default(),
                now,
            );
        }
    }

    /// Counts of goals by status.
    pub fn autonomy_goal_counts(&self, account: &str) -> Result<std::collections::BTreeMap<String, i64>> {
        let mut statement = self.conn().prepare("SELECT status, COUNT(*) FROM autonomy_goals WHERE account = ?1 GROUP BY status")?;
        let rows = statement
            .query_map(params![account], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::Extras;

    const A: &str = "alice";

    fn rig() -> Store {
        let store = Store::in_memory().unwrap();
        for space in ["assistants", "garden", "house"] {
            assert!(store.bot_ensure(A, space, 1).unwrap());
            store
                .conn()
                .execute("INSERT INTO bot_settings (account, space, provider, updated_at) VALUES (?1, ?2, 'demo', 1)", params![A, space])
                .unwrap();
        }
        store
    }

    fn create(store: &Store, text: &str, budget: Option<(u64, &str)>) -> Goal {
        store.autonomy_goal_create(A, A, "assistants", text, &[], 5, budget, &Actor::Person(A.into()), 10).unwrap()
    }

    fn child(store: &Store, parent: &str, space: &str, title: &str) -> String {
        store
            .ticket_create(A, &[space.into(), "assistants".into(), "garden".into()], space, title, "", Some(parent), &Actor::Bot("assistants".into()), 20)
            .unwrap()
            .id
    }

    fn finish(store: &Store, id: &str, space: &str, now: i64) {
        let version = store.ticket_get(A, &[space.into()], id, now).unwrap().ticket.version;
        store
            .ticket_transition(A, &[space.into()], id, TicketState::Done, version, &Actor::Person(A.into()), &Extras::default(), now)
            .unwrap();
    }

    #[test]
    fn a_goal_makes_a_plan_ticket_for_the_dispatcher_with_the_priority_of_the_goal() {
        let store = rig();
        let goal = create(&store, "Keep the garden moving this week", Some((5_000_000, "eur")));
        assert_eq!((goal.status.as_str(), goal.priority, goal.currency.as_str()), ("planning", 5, "EUR"));
        let plan = goal.plan_card.clone().unwrap();
        let ticket = store.ticket_get(A, &["assistants".into()], &plan, 11).unwrap().ticket;
        assert!(ticket.title.starts_with("Goal 1: Keep the garden"));
        assert!(ticket.body.contains("at most 5 EUR"));
        assert!(ticket.body.contains("parent set to THIS ticket"));
        // The plan ticket is a candidate with the priority of the goal.
        let candidates = store.autonomy_candidates(A, 12).unwrap();
        assert_eq!((candidates[0].card_id.clone(), candidates[0].priority), (plan, 5));
        assert_eq!(store.autonomy_goals(A, true).unwrap().len(), 1);
    }

    #[test]
    fn bad_goals_are_refused_and_leave_nothing() {
        let store = rig();
        let make = |text: &str, dispatcher: &str| {
            store.autonomy_goal_create(A, A, dispatcher, text, &[], 0, None, &Actor::Person(A.into()), 1)
        };
        assert!(make("   ", "assistants").is_err());
        assert!(make(&"x".repeat(TEXT_MAX + 1), "assistants").is_err());
        assert_eq!(store.autonomy_goals(A, false).unwrap().len(), 0);
        assert!(store.autonomy_goal_create(A, A, "assistants", "ok", &["x".repeat(81)], 0, None, &Actor::Person(A.into()), 1).is_err());
        assert!(store.autonomy_goal_create(A, A, "assistants", "ok", &[], 0, Some((1, "")), &Actor::Person(A.into()), 1).is_err());
    }

    #[test]
    fn progress_rolls_up_from_the_tickets_below_the_plan() {
        let store = rig();
        let goal = create(&store, "Tidy up", None);
        let plan = goal.plan_card.clone().unwrap();
        let a = child(&store, &plan, "garden", "rake");
        let b = child(&store, &plan, "house", "paint");
        let c = child(&store, &a, "garden", "buy a rake");
        let progress = store.autonomy_goal_progress(A, &goal).unwrap();
        assert_eq!((progress.total, progress.open, progress.percent), (3, 3, 0));
        finish(&store, &c, "garden", 30);
        finish(&store, &b, "house", 31);
        let progress = store.autonomy_goal_progress(A, &goal).unwrap();
        assert_eq!((progress.done, progress.open, progress.percent), (2, 1, 66));
        // The goal belongs to the tickets below it, at any depth.
        assert_eq!(store.autonomy_goal_of_card(A, &c).unwrap().unwrap().id, goal.id);
        assert_eq!(store.autonomy_goal_of_card(A, &plan).unwrap().unwrap().id, goal.id);
    }

    fn plan_ready(store: &Store, plan: &str, now: i64) {
        let version = store.ticket_get(A, &["assistants".into()], plan, now).unwrap().ticket.version;
        store
            .ticket_transition(A, &["assistants".into()], plan, TicketState::NeedsReview, version, &Actor::Bot("assistants".into()), &Extras::default(), now)
            .unwrap();
    }

    #[test]
    fn a_goal_goes_planning_then_active_then_done_and_its_plan_is_closed() {
        let store = rig();
        let goal = create(&store, "Tidy up", None);
        let plan = goal.plan_card.clone().unwrap();
        let a = child(&store, &plan, "garden", "rake");
        // A plan with an open child cannot be closed: it is finished as `needs_review`.
        let version = store.ticket_get(A, &["assistants".into()], &plan, 40).unwrap().ticket.version;
        assert!(store
            .ticket_transition(A, &["assistants".into()], &plan, TicketState::Done, version, &Actor::Person(A.into()), &Extras::default(), 40)
            .is_err());
        assert_eq!(store.autonomy_goals_refresh(A, 41).unwrap(), 0);
        plan_ready(&store, &plan, 42);
        assert_eq!(store.autonomy_goals_refresh(A, 43).unwrap(), 1);
        assert_eq!(store.autonomy_goal(A, goal.id).unwrap().unwrap().status, "active");
        assert_eq!(store.autonomy_goals_refresh(A, 44).unwrap(), 0);
        finish(&store, &a, "garden", 45);
        assert_eq!(store.autonomy_goals_refresh(A, 46).unwrap(), 1);
        assert_eq!(store.autonomy_goal(A, goal.id).unwrap().unwrap().status, "done");
        let plan_state = store.ticket_get(A, &["assistants".into()], &plan, 47).unwrap().ticket.state;
        assert_eq!(plan_state, TicketState::Done);
    }

    #[test]
    fn pause_cancel_and_budget_keep_the_tickets_of_a_goal_from_starting() {
        let store = rig();
        let goal = create(&store, "Tidy up", Some((1_000_000, "EUR")));
        let plan = goal.plan_card.clone().unwrap();
        let a = child(&store, &plan, "garden", "rake");
        assert_eq!(store.autonomy_goal_block(A, &a).unwrap(), (None, 5));
        store.autonomy_goal_update(A, goal.id, &GoalPatch { status: Some("paused".into()), ..Default::default() }, 50).unwrap();
        assert_eq!(store.autonomy_goal_block(A, &a).unwrap().0, Some("goal_paused"));
        assert!(!store.autonomy_candidates(A, 51).unwrap().iter().any(|c| c.card_id == a));
        store.autonomy_goal_update(A, goal.id, &GoalPatch { status: Some("active".into()), ..Default::default() }, 52).unwrap();
        assert!(store.autonomy_candidates(A, 53).unwrap().iter().any(|c| c.card_id == a));
        // Spending: priced usage under the cap passes, at the cap it blocks.
        store.autonomy_rate_set(A, "demo", 1_000_000, 1_000_000).unwrap();
        store.autonomy_ledger_add(A, None, Some(&a), None, "demo", "", 400_000, 100_000, 54).unwrap();
        assert_eq!(store.autonomy_goal_block(A, &a).unwrap().0, None);
        store.autonomy_ledger_add(A, None, Some(&plan), None, "demo", "", 300_000, 200_000, 55).unwrap();
        assert_eq!(store.autonomy_goal_spent(A, &goal).unwrap(), (1_000_000, true));
        assert_eq!(store.autonomy_goal_block(A, &a).unwrap().0, Some("goal_budget"));
        // Raising the cap frees it; removing the rate makes new usage unpriced.
        store.autonomy_goal_update(A, goal.id, &GoalPatch { budget_cap_micro: Some(Some(5_000_000)), ..Default::default() }, 56).unwrap();
        assert_eq!(store.autonomy_goal_block(A, &a).unwrap().0, None);
        store.autonomy_ledger_add(A, None, Some(&a), None, "other", "", 10, 10, 57).unwrap();
        assert_eq!(store.autonomy_goal_block(A, &a).unwrap().0, Some("goal_unpriced"));
        // Cancelling closes it for good.
        store.autonomy_goal_close(A, goal.id, "cancelled", "owner", 58).unwrap();
        assert_eq!(store.autonomy_goal_block(A, &a).unwrap().0, Some("goal_cancelled"));
        assert!(store.autonomy_goal_update(A, goal.id, &GoalPatch { priority: Some(1), ..Default::default() }, 59).is_err());
        assert_eq!(store.autonomy_goals(A, true).unwrap().len(), 0);
        assert_eq!(store.autonomy_goals(A, false).unwrap().len(), 1);
    }

    #[test]
    fn a_question_of_the_plan_ticket_is_the_question_of_the_goal() {
        let store = rig();
        let goal = create(&store, "Tidy up", None);
        let plan = goal.plan_card.clone().unwrap();
        let version = store.ticket_get(A, &["assistants".into()], &plan, 40).unwrap().ticket.version;
        store
            .ticket_transition(
                A,
                &["assistants".into()],
                &plan,
                TicketState::NeedsYou,
                version,
                &Actor::Bot("assistants".into()),
                &Extras { question: Some("Which garden?"), ..Default::default() },
                41,
            )
            .unwrap();
        let (_, state, question) = store.autonomy_goal_plan(A, &goal).unwrap().unwrap();
        assert_eq!((state, question.as_deref()), (TicketState::NeedsYou, Some("Which garden?")));
    }
}
