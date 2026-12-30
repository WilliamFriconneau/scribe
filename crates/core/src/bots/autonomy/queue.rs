// SPDX-License-Identifier: AGPL-3.0-only
//! The durable work queue over the tickets.
//!
//! There is no second queue: the queue is the set of tickets (cards) that are feasible *now*.
//! A ticket is feasible when it is open (or abandoned in progress with no live lease), has no
//! hold and no block, waits on nothing that is not done, has no open child, is not marked
//! `later` or on hold, is not backing off, and its folder has autonomy on and a bound harness.
//! Order: priority first, then age. Caps: a global cap and a cap per folder, counted over the
//! supervision records of the runs that are live.
//!
//! The lease is the one of the tickets ([`crate::tickets`]): claiming takes it, claiming again
//! as the same holder renews it, and [`Store::ticket_reap`] releases an expired one back to
//! `open`. This module adds the rules around it, not another lock.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use crate::error::Result;
use crate::store::Store;
use crate::tickets::{Actor, Extras, TicketState};
/// Runs at once in one folder, unless the folder says otherwise.
pub const DEFAULT_FOLDER_CAP: i64 = 1;
/// Runs at once over all folders, unless the control row says otherwise.
pub const DEFAULT_GLOBAL_CAP: i64 = 2;
/// Failed attempts on one ticket before it is escalated instead of retried.
pub const MAX_STRIKES: i64 = 3;
/// First back-off after a strike, in seconds; it doubles with each strike.
pub const BACKOFF_BASE_SECS: i64 = 600;
/// Longest back-off, in seconds.
pub const BACKOFF_MAX_SECS: i64 = 4 * 3600;
/// Default time a waiting ticket sleeps before the engine opens it again, in seconds.
pub const WAIT_RECHECK_SECS: i64 = 4 * 3600;
/// Tickets looked at in one pass.
pub const CANDIDATE_LIMIT: i64 = 200;

/// A feasible ticket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub card_id: String,
    pub space: String,
    pub title: String,
    pub priority: i64,
    pub created_at: i64,
    /// The harness bound to the folder.
    pub harness: String,
    /// Runs at once allowed in the folder.
    pub folder_cap: i64,
}

/// The supervision record of an autonomous run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunRecord {
    pub id: i64,
    pub space: String,
    pub card_id: String,
    pub bot_run_id: Option<i64>,
    pub harness: String,
    pub credential: String,
    pub state: String,
    pub holder: String,
    pub started_at: i64,
    pub last_event_at: i64,
    pub finished_at: Option<i64>,
    pub owner_pid: Option<u32>,
    pub owner_start: Option<u64>,
    pub child_pid: Option<u32>,
    pub child_start: Option<u64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub outcome: String,
    pub note: String,
}

/// Fields to open a run record with.
#[derive(Clone, Debug)]
pub struct NewRun<'a> {
    pub space: &'a str,
    pub card_id: &'a str,
    pub harness: &'a str,
    pub credential: &'a str,
    pub holder: &'a str,
    pub owner: Option<(u32, u64)>,
}

/// Per-ticket flags. `None` leaves a field as it is; `Some(None)` clears it.
#[derive(Clone, Debug, Default)]
pub struct TicketFlags {
    /// `plan` or `exec` (the default): who may take the ticket, see [`super::modes`].
    pub kind: Option<String>,
    pub milestone: Option<Option<String>>,
    pub on_hold: Option<bool>,
    pub not_before: Option<Option<i64>>,
    pub wake_at: Option<Option<i64>>,
}

/// What the engine remembers of one ticket.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TicketState2 {
    pub kind: String,
    pub milestone: Option<String>,
    pub on_hold: bool,
    pub not_before: Option<i64>,
    pub wake_at: Option<i64>,
    pub strikes: i64,
    pub attempts: i64,
    pub last_outcome: String,
}

/// Picks, in order, the candidates that fit under the caps. Pure.
///
/// `running_by_space` and `running_total` count the live runs. At most `free` are returned.
pub fn choose(
    candidates: &[Candidate],
    running_by_space: &BTreeMap<String, i64>,
    running_total: i64,
    global_cap: i64,
    free: usize,
) -> Vec<Candidate> {
    let mut by_space = running_by_space.clone();
    let mut total = running_total;
    let mut picked: Vec<Candidate> = Vec::new();
    for candidate in candidates {
        if picked.len() >= free || total >= global_cap {
            break;
        }
        let used = by_space.entry(candidate.space.clone()).or_insert(0);
        if *used >= candidate.folder_cap {
            continue;
        }
        *used += 1;
        total += 1;
        picked.push(candidate.clone());
    }
    picked
}

/// Seconds to wait after `strikes` failed attempts. Pure.
pub fn backoff_secs(strikes: i64) -> i64 {
    let shift = (strikes.max(1) - 1).min(10) as u32;
    (BACKOFF_BASE_SECS << shift).min(BACKOFF_MAX_SECS)
}

const RUN_COLUMNS: &str = "id, space, card_id, bot_run_id, harness, credential, state, holder, started_at,
    last_event_at, finished_at, owner_pid, owner_start, child_pid, child_start, input_tokens,
    output_tokens, outcome, note";

fn run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunRecord> {
    Ok(RunRecord {
        id: row.get(0)?,
        space: row.get(1)?,
        card_id: row.get(2)?,
        bot_run_id: row.get(3)?,
        harness: row.get(4)?,
        credential: row.get(5)?,
        state: row.get(6)?,
        holder: row.get(7)?,
        started_at: row.get(8)?,
        last_event_at: row.get(9)?,
        finished_at: row.get(10)?,
        owner_pid: row.get::<_, Option<i64>>(11)?.map(|v| v as u32),
        owner_start: row.get::<_, Option<i64>>(12)?.map(|v| v as u64),
        child_pid: row.get::<_, Option<i64>>(13)?.map(|v| v as u32),
        child_start: row.get::<_, Option<i64>>(14)?.map(|v| v as u64),
        input_tokens: row.get::<_, i64>(15)? as u64,
        output_tokens: row.get::<_, i64>(16)? as u64,
        outcome: row.get(17)?,
        note: row.get(18)?,
    })
}

impl Store {
    /// The feasible tickets now, in the order they should be taken.
    pub fn autonomy_candidates(&self, account: &str, now: i64) -> Result<Vec<Candidate>> {
        let mut statement = self.conn().prepare(
            "SELECT c.id, c.space, c.title, c.priority, c.created_at, s.provider,
                    COALESCE(f.max_concurrent, ?3)
             FROM cards c
             JOIN bots b ON b.account = c.account AND b.space = c.space AND b.retired_at IS NULL
             JOIN bot_settings s ON s.account = c.account AND s.space = c.space AND s.provider IS NOT NULL
             LEFT JOIN card_claims k ON k.card_id = c.id AND k.expires_at > ?2
             LEFT JOIN ticket_meta m ON m.card_id = c.id
             LEFT JOIN autonomy_tickets t ON t.card_id = c.id
             LEFT JOIN autonomy_folders f ON f.account = c.account AND f.space = c.space
             LEFT JOIN autonomy_modes ro ON ro.account = c.account AND ro.space = c.space
             WHERE c.account = ?1 AND c.retired_reason IS NULL
               AND c.state IN ('a_faire', 'en_cours')
               AND (COALESCE(ro.effective, 'hybrid') = 'hybrid' OR COALESCE(ro.effective, 'hybrid') = 'plan' AND COALESCE(t.kind, 'exec') = 'plan'
                    OR COALESCE(ro.effective, 'hybrid') = 'exec' AND COALESCE(t.kind, 'exec') = 'exec')
               AND c.blocked_reason IS NULL AND m.hold IS NULL AND k.card_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM card_deps d JOIN cards o ON o.id = d.depends_on
                   WHERE d.card_id = c.id AND o.state <> 'fait' AND o.retired_reason IS NULL)
               AND NOT EXISTS (SELECT 1 FROM ticket_meta cm JOIN cards cc ON cc.id = cm.card_id
                   WHERE cm.parent_id = c.id AND cc.state <> 'fait' AND cc.retired_reason IS NULL)
               AND COALESCE(t.on_hold, 0) = 0
               AND lower(COALESCE(t.milestone, '')) <> 'later'
               AND (t.not_before IS NULL OR t.not_before <= ?2)
               AND COALESCE(f.enabled, 1) = 1 AND COALESCE(f.max_concurrent, ?3) > 0
             ORDER BY c.priority DESC, c.created_at, c.rank, c.id
             LIMIT ?4",
        )?;
        let rows = statement
            .query_map(params![account, now, DEFAULT_FOLDER_CAP, CANDIDATE_LIMIT], |row| {
                Ok(Candidate {
                    card_id: row.get(0)?,
                    space: row.get(1)?,
                    title: row.get(2)?,
                    priority: row.get(3)?,
                    created_at: row.get(4)?,
                    harness: row.get(5)?,
                    folder_cap: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // The goal a ticket belongs to may hold it back (paused, cancelled, over budget) and
        // gives it its priority when that is higher.
        let has_goals: i64 = self.conn().query_row("SELECT COUNT(*) FROM autonomy_goals WHERE account = ?1", params![account], |row| row.get(0))?;
        if has_goals == 0 {
            return Ok(rows);
        }
        let mut kept = Vec::with_capacity(rows.len());
        for mut candidate in rows {
            let (reason, priority) = self.autonomy_goal_block(account, &candidate.card_id)?;
            if reason.is_none() {
                candidate.priority = candidate.priority.max(priority);
                kept.push(candidate);
            }
        }
        kept.sort_by_key(|candidate| std::cmp::Reverse(candidate.priority));
        Ok(kept)
    }

    /// The tickets to start now, under the global and per-folder caps. Empty when paused or killed.
    pub fn autonomy_next(&self, account: &str, now: i64, free: usize) -> Result<Vec<Candidate>> {
        self.autonomy_next_with(account, now, free, false)
    }

    /// Like [`Store::autonomy_next`]; `ignore_pause` serves a one-off pass asked for while paused.
    /// The kill switch is never ignored.
    pub fn autonomy_next_with(&self, account: &str, now: i64, free: usize, ignore_pause: bool) -> Result<Vec<Candidate>> {
        let control = self.autonomy_control(account)?;
        if control.killed || (control.paused && !ignore_pause) {
            return Ok(Vec::new());
        }
        let candidates = self.autonomy_candidates(account, now)?;
        let live = self.autonomy_live_runs(account)?;
        let mut by_space: BTreeMap<String, i64> = BTreeMap::new();
        for run in &live {
            *by_space.entry(run.space.clone()).or_insert(0) += 1;
        }
        Ok(choose(&candidates, &by_space, live.len() as i64, control.global_cap, free))
    }

    // ---- run records ---------------------------------------------------------------------

    /// Opens the record of a run, `starting`.
    pub fn autonomy_run_start(&self, account: &str, new: &NewRun<'_>, now: i64) -> Result<i64> {
        self.conn().execute(
            "INSERT INTO autonomy_runs (account, space, card_id, harness, credential, holder, started_at,
                                        last_event_at, owner_pid, owner_start)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9)",
            params![
                account,
                new.space,
                new.card_id,
                new.harness,
                new.credential,
                new.holder,
                now,
                new.owner.map(|(pid, _)| pid as i64),
                new.owner.map(|(_, start)| start as i64),
            ],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    /// Heartbeat of a run: the last event time and the tokens so far. Also moves `starting` to `running`.
    pub fn autonomy_run_touch(
        &self,
        id: i64,
        bot_run_id: Option<i64>,
        last_event_at: i64,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE autonomy_runs SET last_event_at = max(last_event_at, ?2), input_tokens = ?3,
                    output_tokens = ?4, bot_run_id = COALESCE(?5, bot_run_id),
                    state = CASE WHEN state = 'starting' THEN 'running' ELSE state END
             WHERE id = ?1 AND state IN ('starting', 'running')",
            params![id, last_event_at, input_tokens as i64, output_tokens as i64, bot_run_id],
        )?;
        Ok(())
    }

    /// Records the child process of a run (pid and start time, never the pid alone).
    pub fn autonomy_run_child(&self, id: i64, pid: u32, start: u64) -> Result<()> {
        self.conn().execute(
            "UPDATE autonomy_runs SET child_pid = ?2, child_start = ?3 WHERE id = ?1",
            params![id, pid as i64, start as i64],
        )?;
        Ok(())
    }

    /// Closes a run record. A record that is already closed is left as it is.
    pub fn autonomy_run_finish(&self, id: i64, state: &str, outcome: &str, note: &str, now: i64) -> Result<bool> {
        let note: String = note.chars().take(300).collect();
        let changed = self.conn().execute(
            "UPDATE autonomy_runs SET state = ?2, outcome = ?3, note = ?4, finished_at = ?5
             WHERE id = ?1 AND state IN ('starting', 'running')",
            params![id, state, outcome, note, now],
        )?;
        Ok(changed == 1)
    }

    /// The runs that are `starting` or `running`.
    pub fn autonomy_live_runs(&self, account: &str) -> Result<Vec<RunRecord>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM autonomy_runs WHERE account = ?1 AND state IN ('starting', 'running') ORDER BY id"
        ))?;
        let rows = statement.query_map(params![account], run_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The last runs, newest first.
    pub fn autonomy_recent_runs(&self, account: &str, limit: usize) -> Result<Vec<RunRecord>> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM autonomy_runs WHERE account = ?1 ORDER BY id DESC LIMIT ?2"
        ))?;
        let rows = statement
            .query_map(params![account, limit as i64], run_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// One run record.
    pub fn autonomy_run(&self, account: &str, id: i64) -> Result<Option<RunRecord>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {RUN_COLUMNS} FROM autonomy_runs WHERE account = ?1 AND id = ?2"),
                params![account, id],
                run_row,
            )
            .optional()?)
    }

    /// Expiry of the live lease that `holder` has on a ticket, if any.
    pub fn autonomy_lease_of(&self, card_id: &str, holder: &str, now: i64) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT expires_at FROM card_claims WHERE card_id = ?1 AND agent = ?2 AND expires_at > ?3",
                params![card_id, holder, now],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// The error text a run of a bot ended with, if any.
    pub fn autonomy_bot_run_error(&self, account: &str, run: i64) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT error FROM bot_runs WHERE id = ?1 AND account = ?2", params![run, account], |row| row.get(0))
            .optional()?
            .flatten())
    }

    // ---- folders and tickets ----------------------------------------------------------

    /// Turns autonomous work on or off in a folder and sets its cap.
    pub fn autonomy_folder_set(&self, account: &str, space: &str, enabled: bool, max_concurrent: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO autonomy_folders (account, space, enabled, max_concurrent) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(account, space) DO UPDATE SET enabled = excluded.enabled, max_concurrent = excluded.max_concurrent",
            params![account, space, enabled as i64, max_concurrent.max(0)],
        )?;
        Ok(())
    }

    /// The folders that have a setting: `(enabled, max_concurrent)`.
    pub fn autonomy_folders(&self, account: &str) -> Result<BTreeMap<String, (bool, i64)>> {
        let mut statement = self.conn().prepare("SELECT space, enabled, max_concurrent FROM autonomy_folders WHERE account = ?1")?;
        let rows = statement
            .query_map(params![account], |row| Ok((row.get::<_, String>(0)?, (row.get::<_, i64>(1)? == 1, row.get::<_, i64>(2)?))))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Asks the engine to look at a folder now: its back-offs are lifted and a `wake` event is sent.
    pub fn autonomy_wake_folder(&self, account: &str, space: &str, now: i64) -> Result<()> {
        self.conn().execute(
            "UPDATE autonomy_tickets SET not_before = NULL WHERE account = ?1 AND card_id IN (SELECT id FROM cards WHERE account = ?1 AND space = ?2)",
            params![account, space],
        )?;
        self.autonomy_emit(account, "wake", space, &serde_json::json!({}), now)?;
        self.autonomy_journal(account, now, "wake", space, &format!("The Veilleur woke the bot of {space}."))
    }

    /// Changes the flags of a ticket (later, on hold, back-off, wake-up time).
    pub fn autonomy_ticket_set(&self, account: &str, card_id: &str, flags: &TicketFlags, now: i64) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO autonomy_tickets (card_id, account, updated_at) VALUES (?1, ?2, ?3)",
            params![card_id, account, now],
        )?;
        if let Some(milestone) = &flags.milestone {
            self.conn().execute(
                "UPDATE autonomy_tickets SET milestone = ?2 WHERE card_id = ?1",
                params![card_id, milestone.as_deref().map(|text| text.trim().to_lowercase())],
            )?;
        }
        if let Some(kind) = &flags.kind {
            if !matches!(kind.as_str(), "plan" | "exec") {
                return Err(crate::error::Error::Invalid("a ticket kind is plan or exec".into()));
            }
            self.conn().execute("UPDATE autonomy_tickets SET kind = ?2 WHERE card_id = ?1", params![card_id, kind])?;
        }
        if let Some(on_hold) = flags.on_hold {
            self.conn().execute(
                "UPDATE autonomy_tickets SET on_hold = ?2 WHERE card_id = ?1",
                params![card_id, on_hold as i64],
            )?;
        }
        if let Some(value) = flags.not_before {
            self.conn().execute("UPDATE autonomy_tickets SET not_before = ?2 WHERE card_id = ?1", params![card_id, value])?;
        }
        if let Some(value) = flags.wake_at {
            self.conn().execute("UPDATE autonomy_tickets SET wake_at = ?2 WHERE card_id = ?1", params![card_id, value])?;
        }
        self.conn().execute("UPDATE autonomy_tickets SET updated_at = ?2 WHERE card_id = ?1", params![card_id, now])?;
        Ok(())
    }

    /// What the engine remembers of a ticket.
    pub fn autonomy_ticket(&self, card_id: &str) -> Result<TicketState2> {
        Ok(self
            .conn()
            .query_row(
                "SELECT milestone, on_hold, not_before, wake_at, strikes, attempts, last_outcome, kind
                 FROM autonomy_tickets WHERE card_id = ?1",
                params![card_id],
                |row| {
                    Ok(TicketState2 {
                        milestone: row.get(0)?,
                        on_hold: row.get::<_, i64>(1)? == 1,
                        not_before: row.get(2)?,
                        wake_at: row.get(3)?,
                        strikes: row.get(4)?,
                        attempts: row.get(5)?,
                        last_outcome: row.get(6)?,
                        kind: row.get(7)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// An attempt starts on the ticket.
    pub fn autonomy_ticket_attempt(&self, account: &str, card_id: &str, run: i64, now: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO autonomy_tickets (card_id, account, attempts, last_run_id, updated_at)
             VALUES (?1, ?2, 1, ?3, ?4)
             ON CONFLICT(card_id) DO UPDATE SET attempts = attempts + 1, last_run_id = excluded.last_run_id,
                updated_at = excluded.updated_at",
            params![card_id, account, run, now],
        )?;
        Ok(())
    }

    /// The attempt moved the ticket: strikes and back-off are forgotten.
    pub fn autonomy_ticket_success(&self, card_id: &str, outcome: &str, now: i64) -> Result<()> {
        self.conn().execute(
            "UPDATE autonomy_tickets SET strikes = 0, not_before = NULL, last_outcome = ?2, updated_at = ?3
             WHERE card_id = ?1",
            params![card_id, outcome, now],
        )?;
        Ok(())
    }

    /// The attempt did not move the ticket. Returns the strikes so far and sets the back-off.
    pub fn autonomy_ticket_strike(&self, account: &str, card_id: &str, outcome: &str, now: i64) -> Result<i64> {
        self.conn().execute(
            "INSERT OR IGNORE INTO autonomy_tickets (card_id, account, updated_at) VALUES (?1, ?2, ?3)",
            params![card_id, account, now],
        )?;
        let strikes: i64 = self.conn().query_row(
            "UPDATE autonomy_tickets SET strikes = strikes + 1, last_outcome = ?2, updated_at = ?3,
                    not_before = ?3 + CASE WHEN strikes + 1 >= ?4 THEN 0 ELSE
                        min(?5, ?6 * (1 << min(strikes, 10))) END
             WHERE card_id = ?1 RETURNING strikes",
            params![card_id, outcome, now, MAX_STRIKES, BACKOFF_MAX_SECS, BACKOFF_BASE_SECS],
            |row| row.get(0),
        )?;
        Ok(strikes)
    }

    /// Opens again the waiting tickets whose wake-up time has come, so that the next pass takes
    /// them. Every wait has its automatic wake-up: a waiting ticket with no time gets one.
    pub fn autonomy_wake_sweep(&self, account: &str, now: i64) -> Result<Vec<String>> {
        // A waiting ticket without a wake-up time gets the default one.
        let unset: Vec<String> = self
            .conn()
            .prepare(
                "SELECT m.card_id FROM ticket_meta m
                 LEFT JOIN autonomy_tickets t ON t.card_id = m.card_id
                 WHERE m.account = ?1 AND m.hold = 'waiting' AND t.wake_at IS NULL",
            )?
            .query_map(params![account], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in &unset {
            self.autonomy_ticket_set(
                account,
                id,
                &TicketFlags { wake_at: Some(Some(now + WAIT_RECHECK_SECS)), ..Default::default() },
                now,
            )?;
        }
        let due: Vec<(String, String)> = self
            .conn()
            .prepare(
                "SELECT m.card_id, c.space FROM ticket_meta m
                 JOIN cards c ON c.id = m.card_id
                 JOIN autonomy_tickets t ON t.card_id = m.card_id
                 WHERE m.account = ?1 AND m.hold = 'waiting' AND t.wake_at <= ?2 AND c.retired_reason IS NULL",
            )?
            .query_map(params![account, now], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut woken = Vec::new();
        for (id, space) in due {
            let scope = vec![space.clone()];
            let Ok(detail) = self.ticket_get(account, &scope, &id, now) else { continue };
            let actor = Actor::Bot(space);
            if self
                .ticket_transition(account, &scope, &id, TicketState::Open, detail.ticket.version, &actor, &Extras::default(), now)
                .is_ok()
            {
                self.autonomy_ticket_set(account, &id, &TicketFlags { wake_at: Some(None), ..Default::default() }, now)?;
                self.autonomy_journal(account, now, "wake", &id, "A waiting ticket reached its wake-up time and is open again.")?;
                woken.push(id);
            }
        }
        Ok(woken)
    }

    /// Open tickets per folder that the queue cannot take, by reason. For the status page.
    pub fn autonomy_blocked_counts(&self, account: &str, now: i64) -> Result<BTreeMap<String, i64>> {
        let mut out = BTreeMap::new();
        let one = |sql: &str| -> Result<i64> { Ok(self.conn().query_row(sql, params![account, now], |row| row.get(0))?) };
        let open = "c.account = ?1 AND c.retired_reason IS NULL AND c.state IN ('a_faire', 'en_cours')";
        out.insert(
            "later".to_string(),
            one(&format!(
                "SELECT COUNT(*) FROM cards c JOIN autonomy_tickets t ON t.card_id = c.id
                 WHERE {open} AND lower(COALESCE(t.milestone, '')) = 'later' AND ?2 = ?2"
            ))?,
        );
        out.insert(
            "on_hold".to_string(),
            one(&format!(
                "SELECT COUNT(*) FROM cards c JOIN autonomy_tickets t ON t.card_id = c.id
                 WHERE {open} AND t.on_hold = 1 AND ?2 = ?2"
            ))?,
        );
        out.insert(
            "backing_off".to_string(),
            one(&format!(
                "SELECT COUNT(*) FROM cards c JOIN autonomy_tickets t ON t.card_id = c.id
                 WHERE {open} AND t.not_before > ?2"
            ))?,
        );
        out.insert(
            "waiting_or_needs_you".to_string(),
            one(&format!(
                "SELECT COUNT(*) FROM cards c LEFT JOIN ticket_meta m ON m.card_id = c.id
                 WHERE {open} AND (m.hold IS NOT NULL OR c.blocked_reason IS NOT NULL) AND ?2 = ?2"
            ))?,
        );
        out.insert(
            "not_for_mode".to_string(),
            one(&format!(
                "SELECT COUNT(*) FROM cards c JOIN autonomy_modes ro ON ro.account = c.account AND ro.space = c.space
                 LEFT JOIN autonomy_tickets t ON t.card_id = c.id
                 WHERE {open} AND ?2 = ?2 AND c.blocked_reason IS NULL
                   AND NOT (ro.effective = 'hybrid' OR (ro.effective = 'plan' AND COALESCE(t.kind, 'exec') = 'plan')
                            OR (ro.effective = 'exec' AND COALESCE(t.kind, 'exec') = 'exec'))"
            ))?,
        );
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::Actor;

    const A: &str = "alice";

    fn cand(card: &str, space: &str, priority: i64, cap: i64) -> Candidate {
        Candidate {
            card_id: card.into(),
            space: space.into(),
            title: card.into(),
            priority,
            created_at: 0,
            harness: "demo".into(),
            folder_cap: cap,
        }
    }

    #[test]
    fn choose_respects_the_order_and_both_caps() {
        let list = vec![cand("a", "x", 9, 1), cand("b", "x", 8, 1), cand("c", "y", 7, 2), cand("d", "y", 6, 2)];
        let picked = choose(&list, &BTreeMap::new(), 0, 3, 10);
        // `b` waits: folder x has a cap of one. Global cap 3 stops after c and d... a, c, d.
        assert_eq!(picked.iter().map(|c| c.card_id.as_str()).collect::<Vec<_>>(), ["a", "c", "d"]);
        // Runs that are already live count.
        let live = BTreeMap::from([("y".to_string(), 2)]);
        let picked = choose(&list, &live, 2, 3, 10);
        assert_eq!(picked.iter().map(|c| c.card_id.as_str()).collect::<Vec<_>>(), ["a"]);
        // `free` limits the batch, and a zero global cap starts nothing.
        assert_eq!(choose(&list, &BTreeMap::new(), 0, 9, 1).len(), 1);
        assert!(choose(&list, &BTreeMap::new(), 0, 0, 9).is_empty());
    }

    #[test]
    fn backoff_doubles_and_is_capped() {
        assert_eq!(backoff_secs(1), 600);
        assert_eq!(backoff_secs(2), 1200);
        assert_eq!(backoff_secs(3), 2400);
        assert_eq!(backoff_secs(30), BACKOFF_MAX_SECS);
        assert_eq!(backoff_secs(0), 600);
    }

    fn rig(spaces: &[&str]) -> Store {
        let store = Store::in_memory().unwrap();
        for space in spaces {
            assert!(store.bot_ensure(A, space, 1).unwrap());
            store
                .conn()
                .execute(
                    "INSERT INTO bot_settings (account, space, provider, updated_at) VALUES (?1, ?2, 'demo', 1)",
                    params![A, space],
                )
                .unwrap();
        }
        store
    }

    fn ticket(store: &Store, space: &str, title: &str, now: i64) -> String {
        store
            .ticket_create(A, &[space.to_string()], space, title, "", None, &Actor::Person(A.into()), now)
            .unwrap()
            .id
    }

    fn ids(store: &Store, now: i64) -> Vec<String> {
        store.autonomy_candidates(A, now).unwrap().into_iter().map(|c| c.title).collect()
    }

    #[test]
    fn only_feasible_tickets_are_candidates() {
        let store = rig(&["dev"]);
        let plain = ticket(&store, "dev", "plain", 10);
        let later = ticket(&store, "dev", "later", 11);
        let hold = ticket(&store, "dev", "hold", 12);
        let backing = ticket(&store, "dev", "backing", 13);
        let blocked_on = ticket(&store, "dev", "blocked-on", 14);
        let dependent = ticket(&store, "dev", "dependent", 15);
        let parent = ticket(&store, "dev", "parent", 16);
        let child = store
            .ticket_create(A, &["dev".into()], "dev", "child", "", Some(&parent), &Actor::Person(A.into()), 17)
            .unwrap()
            .id;
        let flags = |f: TicketFlags, id: &str| store.autonomy_ticket_set(A, id, &f, 20).unwrap();
        flags(TicketFlags { milestone: Some(Some("Later".into())), ..Default::default() }, &later);
        flags(TicketFlags { on_hold: Some(true), ..Default::default() }, &hold);
        flags(TicketFlags { not_before: Some(Some(500)), ..Default::default() }, &backing);
        // `dependent` waits on `blocked-on`, through the ticket rules.
        let version = store.ticket_get(A, &["dev".into()], &dependent, 20).unwrap().ticket.version;
        store
            .ticket_transition(
                A,
                &["dev".into()],
                &dependent,
                TicketState::Waiting,
                version,
                &Actor::Person(A.into()),
                &Extras { waiting_on: &[blocked_on.clone()], ..Default::default() },
                20,
            )
            .unwrap();
        let got = ids(&store, 100);
        assert!(got.contains(&"plain".to_string()));
        assert!(got.contains(&"blocked-on".to_string()));
        assert!(got.contains(&"child".to_string()));
        for absent in ["later", "hold", "backing", "dependent", "parent"] {
            assert!(!got.contains(&absent.to_string()), "{absent} must not be a candidate");
        }
        // Back-off ends with time, and the parent is feasible once its child is done.
        assert!(ids(&store, 600).contains(&"backing".to_string()));
        let version = store.ticket_get(A, &["dev".into()], &child, 20).unwrap().ticket.version;
        store
            .ticket_transition(A, &["dev".into()], &child, TicketState::Done, version, &Actor::Person(A.into()), &Extras::default(), 30)
            .unwrap();
        assert!(ids(&store, 600).contains(&"parent".to_string()));
        let _ = (plain, parent);
    }

    #[test]
    fn a_folder_without_a_bound_harness_or_with_autonomy_off_gives_nothing() {
        let store = rig(&["dev"]);
        assert!(store.bot_ensure(A, "bare", 1).unwrap());
        ticket(&store, "dev", "a", 10);
        ticket(&store, "bare", "b", 10);
        assert_eq!(ids(&store, 100), ["a"]);
        store.autonomy_folder_set(A, "dev", false, 1).unwrap();
        assert!(ids(&store, 100).is_empty());
        store.autonomy_folder_set(A, "dev", true, 0).unwrap();
        assert!(ids(&store, 100).is_empty());
    }

    #[test]
    fn priority_orders_then_age_and_a_live_lease_hides_the_ticket() {
        let store = rig(&["dev"]);
        let first = ticket(&store, "dev", "old", 10);
        let urgent = ticket(&store, "dev", "urgent", 20);
        store.conn().execute("UPDATE cards SET priority = 5 WHERE id = ?1", params![urgent]).unwrap();
        assert_eq!(ids(&store, 100), ["urgent", "old"]);
        store.ticket_claim(A, &["dev".into()], &first, &Actor::Bot("dev".into()), None, 100).unwrap();
        assert_eq!(ids(&store, 101), ["urgent"]);
        // The lease ran out: the ticket is released by the reap and is a candidate again.
        let later = 100 + crate::tickets::LEASE_SECONDS + 1;
        store.ticket_reap(A, later).unwrap();
        assert!(ids(&store, later).contains(&"old".to_string()));
    }

    #[test]
    fn the_queue_never_hands_an_execution_ticket_to_a_plan_bot() {
        use crate::bots::autonomy::modes::Mode;
        let store = rig(&["boss", "worker", "mixed"]);
        let spaces: BTreeMap<String, Option<String>> = ["boss", "worker", "mixed"].iter().map(|s| (s.to_string(), None)).collect();
        // `boss` plans, `worker` executes, `mixed` does both (explicit, whatever the tree says).
        store.autonomy_mode_set(A, "boss", Some(Mode::Plan), &spaces).unwrap();
        store.autonomy_mode_set(A, "worker", Some(Mode::Exec), &spaces).unwrap();
        store.autonomy_mode_set(A, "mixed", Some(Mode::Hybrid), &spaces).unwrap();
        let mut plan_ids = Vec::new();
        for space in ["boss", "worker", "mixed"] {
            ticket(&store, space, &format!("{space} exec"), 10);
            let id = ticket(&store, space, &format!("{space} plan"), 11);
            store.autonomy_ticket_set(A, &id, &TicketFlags { kind: Some("plan".into()), ..Default::default() }, 12).unwrap();
            plan_ids.push(id);
        }
        let mut got = ids(&store, 100);
        got.sort();
        assert_eq!(got, ["boss plan", "mixed exec", "mixed plan", "worker exec"]);
        assert_eq!(store.autonomy_blocked_counts(A, 100).unwrap()["not_for_mode"], 2);
        assert!(store.autonomy_ticket_set(A, &plan_ids[0], &TicketFlags { kind: Some("both".into()), ..Default::default() }, 13).is_err());
        assert_eq!(store.autonomy_ticket(&plan_ids[0]).unwrap().kind, "plan");
    }

    #[test]
    fn next_honours_pause_kill_and_caps() {
        let store = rig(&["dev", "ops"]);
        ticket(&store, "dev", "d1", 10);
        ticket(&store, "dev", "d2", 11);
        ticket(&store, "ops", "o1", 12);
        let titles = |list: Vec<Candidate>| list.into_iter().map(|c| c.title).collect::<Vec<_>>();
        // Folder cap one: one from dev, one from ops; global cap two.
        assert_eq!(titles(store.autonomy_next(A, 100, 10).unwrap()), ["d1", "o1"]);
        store.autonomy_set_paused(A, true, "test", 100).unwrap();
        assert!(store.autonomy_next(A, 100, 10).unwrap().is_empty());
        store.autonomy_set_paused(A, false, "test", 100).unwrap();
        store.autonomy_set_killed(A, true, "test", 100).unwrap();
        assert!(store.autonomy_next(A, 100, 10).unwrap().is_empty());
    }

    #[test]
    fn strikes_back_off_and_reset() {
        let store = rig(&["dev"]);
        let id = ticket(&store, "dev", "t", 10);
        assert_eq!(store.autonomy_ticket_strike(A, &id, "no_transition", 1000).unwrap(), 1);
        assert_eq!(store.autonomy_ticket(&id).unwrap().not_before, Some(1000 + 600));
        assert_eq!(store.autonomy_ticket_strike(A, &id, "no_transition", 2000).unwrap(), 2);
        assert_eq!(store.autonomy_ticket(&id).unwrap().not_before, Some(2000 + 1200));
        assert_eq!(store.autonomy_ticket_strike(A, &id, "no_transition", 3000).unwrap(), 3);
        store.autonomy_ticket_success(&id, "done", 4000).unwrap();
        let state = store.autonomy_ticket(&id).unwrap();
        assert_eq!((state.strikes, state.not_before), (0, None));
    }

    #[test]
    fn a_waiting_ticket_gets_a_wake_up_and_opens_again_when_it_comes() {
        let store = rig(&["dev"]);
        let a = ticket(&store, "dev", "a", 10);
        let b = ticket(&store, "dev", "b", 10);
        let version = store.ticket_get(A, &["dev".into()], &b, 10).unwrap().ticket.version;
        store
            .ticket_transition(
                A,
                &["dev".into()],
                &b,
                TicketState::Waiting,
                version,
                &Actor::Bot("dev".into()),
                &Extras { waiting_on: &[a.clone()], ..Default::default() },
                20,
            )
            .unwrap();
        assert!(store.autonomy_wake_sweep(A, 30).unwrap().is_empty());
        assert_eq!(store.autonomy_ticket(&b).unwrap().wake_at, Some(30 + WAIT_RECHECK_SECS));
        let woken = store.autonomy_wake_sweep(A, 30 + WAIT_RECHECK_SECS).unwrap();
        assert_eq!(woken, [b.clone()]);
        let ticket = store.ticket_get(A, &["dev".into()], &b, 30 + WAIT_RECHECK_SECS).unwrap().ticket;
        assert_eq!(ticket.state, TicketState::Open);
        assert_eq!(store.autonomy_ticket(&b).unwrap().wake_at, None);
    }

    #[test]
    fn run_records_follow_their_life() {
        let store = rig(&["dev"]);
        let id = store
            .autonomy_run_start(A, &NewRun { space: "dev", card_id: "c", harness: "demo", credential: "", holder: "bot:dev", owner: Some((1, 2)) }, 100)
            .unwrap();
        assert_eq!(store.autonomy_live_runs(A).unwrap().len(), 1);
        store.autonomy_run_touch(id, Some(7), 150, 10, 20).unwrap();
        let run = store.autonomy_run(A, id).unwrap().unwrap();
        assert_eq!((run.state.as_str(), run.last_event_at, run.bot_run_id, run.owner_pid), ("running", 150, Some(7), Some(1)));
        assert!(store.autonomy_run_finish(id, "finished", "transitioned", "ok", 200).unwrap());
        assert!(!store.autonomy_run_finish(id, "failed", "x", "late", 300).unwrap());
        assert!(store.autonomy_live_runs(A).unwrap().is_empty());
        assert_eq!(store.autonomy_run(A, id).unwrap().unwrap().outcome, "transitioned");
    }
}
