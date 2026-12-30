// SPDX-License-Identifier: AGPL-3.0-only
//! The watchdog rules: what counts as stuck, and what to do about it.
//!
//! The rules are pure: they take the live runs with what is known about their processes, and the
//! time, and return findings. The server loop gathers the facts, applies the actions and writes
//! one short journal line per finding. Nothing here sleeps or reads a clock.
//!
//! Findings:
//!
//! | Kind | Fact | Action |
//! |---|---|---|
//! | `orphaned` | the process that owned the run is dead (the server restarted) | mark the run orphaned, release the ticket, stop a child that is still alive |
//! | `no_event` | no event for `no_event_secs` | cancel the run, release the ticket, strike |
//! | `timeout` | the run lasts more than `run_timeout_secs` | same |
//! | `child_dead` | the harness process is gone and the run has been silent for a minute | same |
//! | `lease_lost` | the lease of the ticket is gone or expired while the run is live | cancel the run, nothing to release |
//! | `stranded` | a ticket is `in_progress` for a bot with no live run behind it | release it |
//! | `loop` | strikes or attempts reached the limit | escalate to the parent folder, or to the person |
//!
//! **Unknown is not dead.** A process whose state could not be read ([`Liveness::Unknown`]) is
//! never the reason for an action: the other rules still apply to it, and nothing is signalled.

use rusqlite::params;
use serde::Serialize;

use crate::error::Result;
use crate::store::Store;

use super::queue::{RunRecord, MAX_STRIKES};

/// What is known about a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Liveness {
    Alive,
    Dead,
    /// The system could not tell. Never treated as dead.
    Unknown,
}

/// Limits of the watchdog, in seconds and counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// Silence after which a run is stuck.
    pub no_event_secs: i64,
    /// Longest a run may last.
    pub run_timeout_secs: i64,
    /// Silence after which a dead harness process shows as a stuck run.
    pub child_dead_secs: i64,
    /// How long a claim with no run behind it is left alone, for the run that is about to start.
    pub stranded_grace_secs: i64,
    /// Attempts on one ticket, whatever their outcome, before it is escalated.
    pub max_attempts: i64,
}

impl Default for Policy {
    fn default() -> Self {
        Policy { no_event_secs: 15 * 60, run_timeout_secs: 45 * 60, child_dead_secs: 60, stranded_grace_secs: 120, max_attempts: 8 }
    }
}

/// A live run with the facts about it.
#[derive(Clone, Debug)]
pub struct RunView {
    pub run: RunRecord,
    pub owner: Liveness,
    pub child: Liveness,
    /// Expiry of the live lease the run's holder has on its ticket, if any.
    pub lease_expires: Option<i64>,
}

/// What to do about a finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Action {
    /// Stop the run, release the ticket and count a strike.
    Restart,
    /// Mark the run orphaned, release the ticket, stop a surviving child.
    Orphan,
    /// Stop the run; the ticket is not ours any more.
    Cancel,
    /// Give a ticket back.
    Release,
    /// Hand the ticket up: the parent folder, or the person.
    Escalate,
}

/// One thing the watchdog found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub kind: &'static str,
    pub action: Action,
    pub run_id: Option<i64>,
    pub card_id: String,
    pub space: String,
    /// The short journal line.
    pub line: String,
}

/// Applies the run rules. Pure.
pub fn assess_runs(views: &[RunView], now: i64, policy: &Policy) -> Vec<Finding> {
    let mut out = Vec::new();
    for view in views {
        let run = &view.run;
        if !matches!(run.state.as_str(), "starting" | "running") {
            continue;
        }
        let silent = (now - run.last_event_at).max(0);
        let age = (now - run.started_at).max(0);
        let finding = |kind: &'static str, action: Action, line: String| Finding {
            kind,
            action,
            run_id: Some(run.id),
            card_id: run.card_id.clone(),
            space: run.space.clone(),
            line,
        };
        if view.owner == Liveness::Dead {
            out.push(finding(
                "orphaned",
                Action::Orphan,
                format!("Run {} on {} is orphaned: the process that started it is gone.", run.id, short(&run.card_id)),
            ));
        } else if silent >= policy.no_event_secs {
            out.push(finding(
                "no_event",
                Action::Restart,
                format!("Run {} on {} gave no event for {} min: stopped and released.", run.id, short(&run.card_id), silent / 60),
            ));
        } else if age >= policy.run_timeout_secs {
            out.push(finding(
                "timeout",
                Action::Restart,
                format!("Run {} on {} lasted {} min, over the limit: stopped and released.", run.id, short(&run.card_id), age / 60),
            ));
        } else if view.child == Liveness::Dead && silent >= policy.child_dead_secs {
            out.push(finding(
                "child_dead",
                Action::Restart,
                format!("Run {} on {}: the harness process is gone: stopped and released.", run.id, short(&run.card_id)),
            ));
        } else if view.lease_expires.is_none_or(|expires| expires <= now) && age >= policy.stranded_grace_secs {
            out.push(finding(
                "lease_lost",
                Action::Cancel,
                format!("Run {} on {} lost its lease: stopped.", run.id, short(&run.card_id)),
            ));
        }
    }
    out
}

/// A ticket held by a bot with no live run behind the claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stranded {
    pub card_id: String,
    pub space: String,
    pub holder: String,
    pub claimed_at: i64,
}

/// A ticket whose attempts did not lead anywhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Troubled {
    pub card_id: String,
    pub space: String,
    pub strikes: i64,
    pub attempts: i64,
}

/// Applies the ticket rules: stranded claims and loops. Pure.
pub fn assess_tickets(stranded: &[Stranded], troubled: &[Troubled], now: i64, policy: &Policy) -> Vec<Finding> {
    let mut out = Vec::new();
    for ticket in stranded {
        if now - ticket.claimed_at < policy.stranded_grace_secs {
            continue;
        }
        out.push(Finding {
            kind: "stranded",
            action: Action::Release,
            run_id: None,
            card_id: ticket.card_id.clone(),
            space: ticket.space.clone(),
            line: format!("Ticket {} was left in progress by {} with no run: released.", short(&ticket.card_id), ticket.holder),
        });
    }
    for ticket in troubled {
        if ticket.strikes >= MAX_STRIKES || ticket.attempts >= policy.max_attempts {
            out.push(Finding {
                kind: "loop",
                action: Action::Escalate,
                run_id: None,
                card_id: ticket.card_id.clone(),
                space: ticket.space.clone(),
                line: format!(
                    "Ticket {} went round in circles ({} strikes, {} attempts): escalated.",
                    short(&ticket.card_id),
                    ticket.strikes,
                    ticket.attempts
                ),
            });
        }
    }
    out
}

fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

impl Store {
    /// Tickets that a bot holds in progress while no live run of the engine is behind them.
    pub fn autonomy_stranded(&self, account: &str, now: i64) -> Result<Vec<Stranded>> {
        let mut statement = self.conn().prepare(
            "SELECT c.id, c.space, k.agent, k.claimed_at FROM card_claims k
             JOIN cards c ON c.id = k.card_id
             WHERE k.account = ?1 AND k.expires_at > ?2 AND k.agent LIKE 'bot:%' AND c.state = 'en_cours'
               AND NOT EXISTS (SELECT 1 FROM autonomy_runs r WHERE r.card_id = c.id AND r.state IN ('starting', 'running'))",
        )?;
        let rows = statement
            .query_map(params![account, now], |row| {
                Ok(Stranded { card_id: row.get(0)?, space: row.get(1)?, holder: row.get(2)?, claimed_at: row.get(3)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Open tickets with strikes or attempts on record.
    pub fn autonomy_troubled(&self, account: &str) -> Result<Vec<Troubled>> {
        let mut statement = self.conn().prepare(
            "SELECT c.id, c.space, t.strikes, t.attempts FROM autonomy_tickets t
             JOIN cards c ON c.id = t.card_id
             WHERE t.account = ?1 AND c.retired_reason IS NULL AND c.state <> 'fait' AND (t.strikes > 0 OR t.attempts > 0)",
        )?;
        let rows = statement
            .query_map(params![account], |row| {
                Ok(Troubled { card_id: row.get(0)?, space: row.get(1)?, strikes: row.get(2)?, attempts: row.get(3)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Forgets the strikes and attempts of a ticket (after an escalation, or when it is reopened).
    pub fn autonomy_ticket_reset(&self, card_id: &str, now: i64) -> Result<()> {
        self.conn().execute(
            "UPDATE autonomy_tickets SET strikes = 0, attempts = 0, not_before = NULL, updated_at = ?2 WHERE card_id = ?1",
            params![card_id, now],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: i64, started: i64, last_event: i64) -> RunRecord {
        RunRecord {
            id,
            space: "dev".into(),
            card_id: format!("card-{id:08}"),
            bot_run_id: None,
            harness: "demo".into(),
            credential: String::new(),
            state: "running".into(),
            holder: "bot:dev".into(),
            started_at: started,
            last_event_at: last_event,
            finished_at: None,
            owner_pid: Some(1),
            owner_start: Some(1),
            child_pid: None,
            child_start: None,
            input_tokens: 0,
            output_tokens: 0,
            outcome: String::new(),
            note: String::new(),
        }
    }

    fn view(run: RunRecord) -> RunView {
        RunView { run, owner: Liveness::Alive, child: Liveness::Unknown, lease_expires: Some(1_000_000) }
    }

    const P: Policy = Policy { no_event_secs: 900, run_timeout_secs: 2700, child_dead_secs: 60, stranded_grace_secs: 120, max_attempts: 8 };

    fn kinds(findings: &[Finding]) -> Vec<&'static str> {
        findings.iter().map(|f| f.kind).collect()
    }

    #[test]
    fn a_healthy_run_is_left_alone() {
        let views = [view(run(1, 1000, 1500))];
        assert!(assess_runs(&views, 1600, &P).is_empty());
    }

    #[test]
    fn silence_age_and_dead_children_are_found_in_that_order_of_gravity() {
        let silent = view(run(1, 1000, 1000));
        assert_eq!(kinds(&assess_runs(&[silent.clone()], 1000 + 899, &P)), Vec::<&str>::new());
        assert_eq!(kinds(&assess_runs(&[silent], 1000 + 900, &P)), ["no_event"]);
        // Busy but too long: events keep coming and the run is still stopped.
        let long = view(run(2, 1000, 1000 + 2699));
        assert_eq!(kinds(&assess_runs(&[long], 1000 + 2700, &P)), ["timeout"]);
        // The harness process is gone and nothing came for a minute.
        let mut dead_child = view(run(3, 1000, 1100));
        dead_child.child = Liveness::Dead;
        assert!(assess_runs(&[dead_child.clone()], 1130, &P).is_empty());
        assert_eq!(kinds(&assess_runs(&[dead_child], 1160, &P)), ["child_dead"]);
    }

    #[test]
    fn an_unknown_process_is_never_dead() {
        let mut unknown = view(run(1, 1000, 1100));
        unknown.owner = Liveness::Unknown;
        unknown.child = Liveness::Unknown;
        assert!(assess_runs(&[unknown.clone()], 1200, &P).is_empty());
        // The silence rule still applies to it.
        assert_eq!(kinds(&assess_runs(&[unknown], 1100 + 900, &P)), ["no_event"]);
        let mut dead = view(run(2, 1000, 1100));
        dead.owner = Liveness::Dead;
        let findings = assess_runs(&[dead], 1200, &P);
        assert_eq!(kinds(&findings), ["orphaned"]);
        assert_eq!(findings[0].action, Action::Orphan);
    }

    #[test]
    fn a_lost_lease_stops_the_run_but_a_new_run_is_given_time() {
        let mut lost = view(run(1, 1000, 1100));
        lost.lease_expires = None;
        assert!(assess_runs(&[lost.clone()], 1050, &P).is_empty());
        let findings = assess_runs(&[lost.clone()], 1200, &P);
        assert_eq!((kinds(&findings), findings[0].action), (vec!["lease_lost"], Action::Cancel));
        lost.lease_expires = Some(1150);
        assert_eq!(kinds(&assess_runs(&[lost], 1200, &P)), ["lease_lost"]);
    }

    #[test]
    fn finished_runs_are_ignored() {
        let mut done = view(run(1, 0, 0));
        done.run.state = "finished".into();
        assert!(assess_runs(&[done], 100_000, &P).is_empty());
    }

    #[test]
    fn stranded_claims_and_loops_are_found() {
        let stranded = [
            Stranded { card_id: "aaaaaaaa1".into(), space: "dev".into(), holder: "bot:dev".into(), claimed_at: 1000 },
            Stranded { card_id: "bbbbbbbb2".into(), space: "dev".into(), holder: "bot:dev".into(), claimed_at: 1950 },
        ];
        let troubled = [
            Troubled { card_id: "c1".into(), space: "dev".into(), strikes: 3, attempts: 3 },
            Troubled { card_id: "c2".into(), space: "dev".into(), strikes: 1, attempts: 8 },
            Troubled { card_id: "c3".into(), space: "dev".into(), strikes: 2, attempts: 4 },
        ];
        let findings = assess_tickets(&stranded, &troubled, 2000, &P);
        assert_eq!(
            findings.iter().map(|f| (f.kind, f.card_id.as_str())).collect::<Vec<_>>(),
            [("stranded", "aaaaaaaa1"), ("loop", "c1"), ("loop", "c2")]
        );
        assert_eq!(findings[1].action, Action::Escalate);
    }

    #[test]
    fn the_store_finds_a_claim_with_no_run_and_troubled_tickets() {
        use crate::tickets::Actor;
        let store = Store::in_memory().unwrap();
        let a = "alice";
        let id = store.ticket_create(a, &["dev".into()], "dev", "t", "", None, &Actor::Person(a.into()), 10).unwrap().id;
        assert!(store.autonomy_stranded(a, 20).unwrap().is_empty());
        store.ticket_claim(a, &["dev".into()], &id, &Actor::Bot("dev".into()), None, 20).unwrap();
        assert_eq!(store.autonomy_stranded(a, 30).unwrap().len(), 1);
        // With a live run behind it the claim is not stranded.
        let run = store
            .autonomy_run_start(
                a,
                &super::super::queue::NewRun { space: "dev", card_id: &id, harness: "demo", credential: "", holder: "bot:dev", owner: None },
                21,
            )
            .unwrap();
        assert!(store.autonomy_stranded(a, 30).unwrap().is_empty());
        store.autonomy_run_finish(run, "finished", "no_transition", "", 40).unwrap();
        assert_eq!(store.autonomy_stranded(a, 50).unwrap().len(), 1);
        store.autonomy_ticket_strike(a, &id, "no_transition", 50).unwrap();
        assert_eq!(store.autonomy_troubled(a).unwrap()[0].strikes, 1);
        store.autonomy_ticket_reset(&id, 60).unwrap();
        assert_eq!(store.autonomy_troubled(a).unwrap().len(), 0);
    }
}
