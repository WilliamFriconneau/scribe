// SPDX-License-Identifier: AGPL-3.0-only
//! The switches, the heartbeat, the short journal and the status snapshot.
//!
//! - **Pause** stops new runs; the ones going finish.
//! - **Kill** (the kill switch) stops new runs and asks every running one to stop. It stays
//!   until someone resumes: a restart does not clear it.
//! - The **heartbeat** is the time of the last pass of the loop and a short note. A status that
//!   shows an old heartbeat means the loop is not running, whatever else the page says.

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::error::Result;
use crate::store::Store;

use super::pacing;
use super::queue::DEFAULT_GLOBAL_CAP;

/// Longest a run may take, in seconds, before the watchdog stops it.
pub const DEFAULT_RUN_TIMEOUT_SECS: i64 = 45 * 60;
/// Lines of the journal that are kept per account.
pub const JOURNAL_KEEP: i64 = 500;

/// The control row of an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub paused: bool,
    pub killed: bool,
    pub global_cap: i64,
    pub run_once: bool,
    pub history_cursor: i64,
    pub journal_cursor: i64,
    pub last_tick_at: Option<i64>,
    pub last_tick_note: String,
    pub updated_by: String,
}

impl Default for Control {
    fn default() -> Self {
        Control {
            paused: false,
            killed: false,
            global_cap: DEFAULT_GLOBAL_CAP,
            run_once: false,
            history_cursor: 0,
            journal_cursor: 0,
            last_tick_at: None,
            last_tick_note: String::new(),
            updated_by: String::new(),
        }
    }
}

impl Store {
    /// The control row, or the defaults when there is none.
    pub fn autonomy_control(&self, account: &str) -> Result<Control> {
        Ok(self
            .conn()
            .query_row(
                "SELECT paused, killed, global_cap, run_once, history_cursor, journal_cursor,
                        last_tick_at, last_tick_note, updated_by
                 FROM autonomy_control WHERE account = ?1",
                params![account],
                |row| {
                    Ok(Control {
                        paused: row.get::<_, i64>(0)? == 1,
                        killed: row.get::<_, i64>(1)? == 1,
                        global_cap: row.get(2)?,
                        run_once: row.get::<_, i64>(3)? == 1,
                        history_cursor: row.get(4)?,
                        journal_cursor: row.get(5)?,
                        last_tick_at: row.get(6)?,
                        last_tick_note: row.get(7)?,
                        updated_by: row.get(8)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    fn autonomy_control_row(&self, account: &str, now: i64) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO autonomy_control (account, updated_at) VALUES (?1, ?2)",
            params![account, now],
        )?;
        Ok(())
    }

    /// Pauses or resumes. Resuming also lifts the kill switch: one gesture to start again.
    pub fn autonomy_set_paused(&self, account: &str, paused: bool, by: &str, now: i64) -> Result<()> {
        self.autonomy_control_row(account, now)?;
        self.conn().execute(
            "UPDATE autonomy_control SET paused = ?2, killed = CASE WHEN ?2 = 0 THEN 0 ELSE killed END,
                    updated_at = ?3, updated_by = ?4 WHERE account = ?1",
            params![account, paused as i64, now, by],
        )?;
        self.autonomy_journal(account, now, "control", "", &format!("{} by {by}.", if paused { "Paused" } else { "Resumed" }))
    }

    /// Sets or lifts the kill switch. A kill also pauses, so lifting it alone does not start work.
    pub fn autonomy_set_killed(&self, account: &str, killed: bool, by: &str, now: i64) -> Result<()> {
        self.autonomy_control_row(account, now)?;
        self.conn().execute(
            "UPDATE autonomy_control SET killed = ?2, paused = CASE WHEN ?2 = 1 THEN 1 ELSE paused END,
                    updated_at = ?3, updated_by = ?4 WHERE account = ?1",
            params![account, killed as i64, now, by],
        )?;
        self.autonomy_journal(
            account,
            now,
            "control",
            "",
            &format!("Kill switch {} by {by}.", if killed { "set: every run is stopped" } else { "lifted" }),
        )
    }

    /// Sets the global cap of runs at once.
    pub fn autonomy_set_global_cap(&self, account: &str, cap: i64, now: i64) -> Result<()> {
        self.autonomy_control_row(account, now)?;
        self.conn().execute(
            "UPDATE autonomy_control SET global_cap = ?2, updated_at = ?3 WHERE account = ?1",
            params![account, cap.max(0), now],
        )?;
        Ok(())
    }

    /// Asks for one pass now, even while paused (the CLI `run-once`).
    pub fn autonomy_request_run_once(&self, account: &str, now: i64) -> Result<()> {
        self.autonomy_control_row(account, now)?;
        self.conn().execute("UPDATE autonomy_control SET run_once = 1 WHERE account = ?1", params![account])?;
        Ok(())
    }

    /// Takes the run-once request: true once, then false.
    pub fn autonomy_take_run_once(&self, account: &str) -> Result<bool> {
        Ok(self.conn().execute("UPDATE autonomy_control SET run_once = 0 WHERE account = ?1 AND run_once = 1", params![account])? == 1)
    }

    /// Writes the heartbeat.
    pub fn autonomy_heartbeat(&self, account: &str, now: i64, note: &str) -> Result<()> {
        self.autonomy_control_row(account, now)?;
        let note: String = note.chars().take(200).collect();
        self.conn().execute(
            "UPDATE autonomy_control SET last_tick_at = ?2, last_tick_note = ?3 WHERE account = ?1",
            params![account, now, note],
        )?;
        Ok(())
    }

    /// Remembers how far the card journal and the event journal were read.
    pub fn autonomy_set_cursors(&self, account: &str, history: i64, journal: i64, now: i64) -> Result<()> {
        self.autonomy_control_row(account, now)?;
        self.conn().execute(
            "UPDATE autonomy_control SET history_cursor = ?2, journal_cursor = ?3 WHERE account = ?1",
            params![account, history, journal],
        )?;
        Ok(())
    }

    /// The last sequence number of the event journal of the account: it changes when a folder is
    /// created, moved or renamed, so a cached tree is good while it stays the same.
    pub fn autonomy_events_seq(&self, account: &str) -> Result<i64> {
        Ok(self.conn().query_row("SELECT COALESCE(MAX(seq), 0) FROM events WHERE account = ?1", params![account], |row| row.get(0))?)
    }

    /// Appends a line to the short journal and keeps the last [`JOURNAL_KEEP`].
    pub fn autonomy_journal(&self, account: &str, now: i64, kind: &str, subject: &str, line: &str) -> Result<()> {
        let line: String = line.chars().take(240).collect();
        self.conn().execute(
            "INSERT INTO autonomy_journal (account, at, kind, subject, line) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![account, now, kind, subject, line],
        )?;
        self.conn().execute(
            "DELETE FROM autonomy_journal WHERE account = ?1 AND id <= (SELECT MAX(id) FROM autonomy_journal WHERE account = ?1) - ?2",
            params![account, JOURNAL_KEEP],
        )?;
        Ok(())
    }

    /// The last journal lines, newest first: `(at, kind, subject, line)`.
    pub fn autonomy_journal_tail(&self, account: &str, limit: usize) -> Result<Vec<(i64, String, String, String)>> {
        let mut statement = self.conn().prepare(
            "SELECT at, kind, subject, line FROM autonomy_journal WHERE account = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = statement
            .query_map(params![account, limit as i64], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The status of the engine: what the page, the route and the CLI show.
    ///
    /// `stuck_after` is the silence, in seconds, after which a live run counts as stuck.
    pub fn autonomy_status(&self, account: &str, now: i64, stuck_after: i64) -> Result<Value> {
        let control = self.autonomy_control(account)?;
        let live = self.autonomy_live_runs(account)?;
        let stuck = live.iter().filter(|run| now - run.last_event_at >= stuck_after).count();
        let queue = self.autonomy_candidates(account, now)?;
        let mut folders: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
        for candidate in &queue {
            *folders.entry(candidate.space.clone()).or_insert(0) += 1;
        }
        let next = self.autonomy_next_wakeups(account, now, 8)?;
        let spend = self.autonomy_spend_today(account, now)?;
        let state = if control.killed {
            "killed"
        } else if control.paused {
            "paused"
        } else {
            "running"
        };
        Ok(json!({
            "state": state,
            "paused": control.paused,
            "killed": control.killed,
            "global_cap": control.global_cap,
            "queue_depth": queue.len(),
            "queue_by_folder": folders,
            "blocked": self.autonomy_blocked_counts(account, now)?,
            "running": live.iter().map(|run| json!({
                "id": run.id, "space": run.space, "ticket": run.card_id, "harness": run.harness,
                "started_at": run.started_at, "last_event_at": run.last_event_at,
                "silent_seconds": (now - run.last_event_at).max(0),
            })).collect::<Vec<_>>(),
            "running_count": live.len(),
            "stuck_count": stuck,
            "stuck_after_seconds": stuck_after,
            "last_tick_at": control.last_tick_at,
            "last_tick_age_seconds": control.last_tick_at.map(|at| (now - at).max(0)),
            "last_tick_note": control.last_tick_note,
            "next_wakeups": next,
            "spend_today": spend,
            "goals": self.autonomy_goal_counts(account)?,
            "pacing": pacing::describe(&self.autonomy_pace_all(account, now)?),
            "journal": self.autonomy_journal_tail(account, 10)?.into_iter()
                .map(|(at, kind, subject, line)| json!({ "at": at, "kind": kind, "subject": subject, "line": line }))
                .collect::<Vec<_>>(),
            "now": now,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switches_and_the_heartbeat_are_persisted() {
        let store = Store::in_memory().unwrap();
        let a = "alice";
        assert_eq!(store.autonomy_control(a).unwrap(), Control::default());
        store.autonomy_set_killed(a, true, "owner", 10).unwrap();
        let control = store.autonomy_control(a).unwrap();
        assert!(control.killed && control.paused);
        // Lifting the kill alone leaves it paused; resuming lifts both.
        store.autonomy_set_killed(a, false, "owner", 11).unwrap();
        assert!(store.autonomy_control(a).unwrap().paused);
        store.autonomy_set_killed(a, true, "owner", 12).unwrap();
        store.autonomy_set_paused(a, false, "owner", 13).unwrap();
        let control = store.autonomy_control(a).unwrap();
        assert!(!control.killed && !control.paused);
        store.autonomy_heartbeat(a, 99, "pass: 2 started").unwrap();
        assert_eq!(store.autonomy_control(a).unwrap().last_tick_at, Some(99));
        store.autonomy_request_run_once(a, 100).unwrap();
        assert!(store.autonomy_take_run_once(a).unwrap());
        assert!(!store.autonomy_take_run_once(a).unwrap());
    }

    #[test]
    fn the_journal_keeps_the_last_lines() {
        let store = Store::in_memory().unwrap();
        for n in 0..(JOURNAL_KEEP + 20) {
            store.autonomy_journal("a", n, "k", "", &format!("line {n}")).unwrap();
        }
        let tail = store.autonomy_journal_tail("a", 1000).unwrap();
        assert_eq!(tail.len() as i64, JOURNAL_KEEP);
        assert_eq!(tail[0].3, format!("line {}", JOURNAL_KEEP + 19));
    }

    #[test]
    fn the_status_has_the_documented_members() {
        let store = Store::in_memory().unwrap();
        let status = store.autonomy_status("a", 1000, 600).unwrap();
        for key in [
            "state", "queue_depth", "running", "running_count", "stuck_count", "last_tick_at",
            "next_wakeups", "spend_today", "paused", "killed", "journal", "pacing",
        ] {
            assert!(status.get(key).is_some(), "missing {key}");
        }
        assert_eq!(status["state"], "running");
        assert_eq!(status["queue_depth"], 0);
    }
}
