// SPDX-License-Identifier: AGPL-3.0-only
//! The worker: takes the next feasible ticket, runs the bot of its folder on it, and requires
//! the run to end with a state change and a short result comment.
//!
//! The rule of the owner, kept as code: *finish the task, then take the next ticket; never say
//! there is nothing to do while a feasible ticket is open.* A run that ends with its ticket still
//! in progress gets one more turn that says so. If that fails too, the ticket is given back with
//! a comment, a strike is counted and a back-off applies; at three strikes it is escalated. A
//! run that ends is followed at once by a new pass, so a queue drains at the speed of the bots.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use arcula_core::bots::autonomy::pacing::Pace;
use arcula_core::bots::autonomy::queue::{Candidate, NewRun, MAX_STRIKES, WAIT_RECHECK_SECS};
use arcula_core::bots::autonomy::queue::TicketFlags;
use arcula_core::bots::write::RunEnd;
use arcula_core::tickets::{Actor, Ticket, TicketState};
use arcula_core::Store;
use serde_json::json;

use super::{pace_of, Control, LiveRun, Stop, Supervisor};
use crate::bots::chat::Channel;
use crate::bots::engine::{Engine, Progress};
use crate::bots::provider::supervisor::{self as procs, ProcessState};
use crate::bots::provider::CancelToken;

/// Seconds a ticket is left alone after a person's chat held its folder.
const BUSY_BACKOFF_SECS: i64 = 60;

/// What the bot is told about a ticket.
struct Task {
    id: String,
    space: String,
    title: String,
    body: String,
    version: i64,
    comments: Vec<String>,
}

impl Task {
    fn of(ticket: &Ticket) -> Task {
        Task {
            id: ticket.id.clone(),
            space: ticket.space.clone(),
            title: ticket.title.clone(),
            body: ticket.body.clone(),
            version: ticket.version,
            comments: ticket.comments.iter().map(|c| format!("{}: {}", c.author, c.text)).collect(),
        }
    }

    fn prompt(&self) -> String {
        let mut text = format!(
            "You are working on ticket {id} in folder {space}, on your own: nobody is at the keyboard, so do not ask questions in the chat.\n\
             You hold the ticket. Its version is {version}.\n\n\
             Title: {title}\n",
            id = self.id,
            space = self.space,
            version = self.version,
            title = self.title
        );
        if !self.body.trim().is_empty() {
            text.push_str(&format!("Details:\n{}\n", self.body.trim()));
        }
        if !self.comments.is_empty() {
            text.push_str("\nLast comments:\n");
            for comment in &self.comments {
                text.push_str(&format!("- {comment}\n"));
            }
        }
        text.push_str(&format!(
            "\nRules for this ticket:\n\
             1. Do the work inside your folder, under its laws.\n\
             2. Leave one short result comment with ticket_comment.\n\
             3. End the turn by moving the ticket with ticket_transition (expected_version {version}): `done` with a short result, \
                `needs_review`, `needs_you` with your question, or `waiting` with the tickets you wait for in waiting_on.\n\
             4. If you wait for something outside, such as tests or a build, create a ticket for that check with ticket_create \
                and move this ticket to `waiting` on it. A plain sentence such as \"waiting for the tests\" does not count: the ticket must move.\n\
             5. Never say there is nothing to do while this ticket can be done. If you cannot do it, say why in the comment and \
                move it to `needs_you` with your question.",
            version = self.version
        ));
        text
    }

    fn continuation(&self, version: i64) -> String {
        format!(
            "Your turn ended but ticket {id} is still in progress (version {version}). Finish it now: add one short result comment with \
             ticket_comment, then move the ticket with ticket_transition (expected_version {version}) to `done`, `needs_review`, \
             `needs_you` with a question, or `waiting` on the tickets you wait for. Do not answer in plain text only.",
            id = self.id
        )
    }
}

impl Supervisor {
    pub(super) fn start_runs(self: &Arc<Self>, store: &Store, account: &str, now: i64, control: &Control, tree: &arcula_core::bots::autonomy::budgets::Tree) -> Result<usize, String> {
        let e = |error: arcula_core::Error| error.to_string();
        let forced = store.autonomy_take_run_once(account).map_err(e)?;
        let mine = self.live_runs().iter().filter(|run| run.account == account).count();
        let free = (control.global_cap.max(0) as usize).saturating_sub(mine);
        if free == 0 && !forced {
            return Ok(0);
        }
        let picks = store.autonomy_next_with(account, now, free.max(usize::from(forced)), forced).map_err(e)?;
        let mut started = 0;
        for candidate in picks {
            let credential = store
                .provider_get(account, &candidate.harness)
                .ok()
                .flatten()
                .and_then(|row| row.credential_ref)
                .unwrap_or_default();
            let live = self.live_usage();
            let key = format!("pace:{}", candidate.harness);
            match pace_of(store, account, &candidate.harness, &credential, now, &live, true, &candidate.space, tree) {
                Pace::Stop { reason, until } => {
                    let line = match until {
                        Some(at) => format!("Harness {} is stopped until {at} ({reason}).", candidate.harness),
                        None => format!("Harness {} is stopped ({reason}).", candidate.harness),
                    };
                    self.note_once(store, account, now, "pacing", &key, &line);
                    continue;
                }
                Pace::Slow { reason, gap_secs } => {
                    let busy = self.live_runs().iter().any(|run| run.harness == candidate.harness);
                    let last = store.autonomy_last_start(account, Some(&candidate.harness)).map_err(e)?;
                    self.note_once(store, account, now, "pacing", &key, &format!("Harness {} is slowed down ({reason}).", candidate.harness));
                    if busy || last.is_some_and(|at| now - at < gap_secs) {
                        continue;
                    }
                }
                Pace::Go => self.clear_note(&key),
            }
            match self.start_one(store, account, now, &candidate, &credential) {
                Ok(true) => started += 1,
                Ok(false) => {}
                Err(error) => {
                    let _ = store.autonomy_journal(account, now, "error", &candidate.card_id, &format!("Could not start a run: {error}."));
                }
            }
        }
        Ok(started)
    }

    /// Claims the ticket, opens the record, and spawns the run. `Ok(false)` means it was not ours to take.
    fn start_one(self: &Arc<Self>, store: &Store, account: &str, now: i64, candidate: &Candidate, credential: &str) -> Result<bool, String> {
        let space = candidate.space.clone();
        let actor = Actor::Bot(space.clone());
        let scope = vec![space.clone()];
        let ticket = match store.ticket_claim(account, &scope, &candidate.card_id, &actor, None, now) {
            Ok(ticket) => ticket,
            // Someone else was first, or the ticket moved: not an error.
            Err(_) => return Ok(false),
        };
        // The channel of the folder shows the run live in the chat. When a person is in the
        // middle of a reply, the ticket waits a minute; a second run of our own gets a private channel.
        let shared = self.chat.channel(account, &space);
        let (channel, cancel) = match shared.begin_turn() {
            Some(token) => (shared, token),
            None if self.live_runs().iter().any(|run| run.account == account && run.space == space) => {
                (Arc::new(Channel::new()), CancelToken::new())
            }
            None => {
                let _ = store.ticket_release(account, &scope, &candidate.card_id, &actor, None, now);
                let _ = store.autonomy_ticket_set(
                    account,
                    &candidate.card_id,
                    &TicketFlags { not_before: Some(Some(now + BUSY_BACKOFF_SECS)), ..Default::default() },
                    now,
                );
                return Ok(false);
            }
        };
        let owner = self.me.map(|me| (me.pid, me.start_ticks));
        let holder = actor.identity();
        let run_id = match store.autonomy_run_start(
            account,
            &NewRun { space: &space, card_id: &candidate.card_id, harness: &candidate.harness, credential, holder: &holder, owner },
            now,
        ) {
            Ok(id) => id,
            Err(error) => {
                channel.end_turn();
                let _ = store.ticket_release(account, &scope, &candidate.card_id, &actor, None, now);
                return Err(error.to_string());
            }
        };
        let _ = store.autonomy_ticket_attempt(account, &candidate.card_id, run_id, now);
        let live = Arc::new(LiveRun {
            id: run_id,
            account: account.to_string(),
            space: space.clone(),
            card_id: candidate.card_id.clone(),
            harness: candidate.harness.clone(),
            credential: credential.to_string(),
            progress: Arc::new(Progress::starting_at(arcula_core::now())),
            cancel: Mutex::new(cancel.clone()),
            stop: Mutex::new(None),
            stop_at: AtomicI64::new(0),
            force_abort: AtomicBool::new(false),
            seen_event: AtomicI64::new(0),
            worker: None,
            ledger_card: candidate.card_id.clone(),
        });
        self.live.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id, live.clone());
        let _ = store.autonomy_journal(
            account,
            now,
            "start",
            &candidate.card_id,
            &format!("Run {run_id} started on ticket {} in {space} with {}.", candidate.card_id.chars().take(8).collect::<String>(), candidate.harness),
        );
        let this = self.clone();
        let task = Task::of(&ticket);
        tokio::spawn(async move { this.drive(live, channel, cancel, task).await });
        Ok(true)
    }

    /// Runs the turns of one ticket, supervises them, and settles the outcome.
    async fn drive(self: Arc<Self>, live: Arc<LiveRun>, channel: Arc<Channel>, first: CancelToken, task: Task) {
        let mut cancel = first;
        let mut prompt = task.prompt();
        let mut turns = 0u32;
        let mut failed: Option<String> = None;
        loop {
            *live.cancel.lock().unwrap_or_else(|e| e.into_inner()) = cancel.clone();
            if live.stop_request().is_some() {
                cancel.cancel();
            }
            let engine = Engine::new(self.chat.clone(), self.app.clone(), channel.clone(), &live.account, cancel.clone());
            let engine = match engine {
                Ok(engine) => engine.with_progress(live.progress.clone()),
                Err(unavailable) => {
                    failed = Some(unavailable.0);
                    channel.end_turn();
                    break;
                }
            };
            let space = task.space.clone();
            let text = prompt.clone();
            let handle = tokio::spawn(async move {
                let mut engine = engine;
                engine.task(&space, &text).await;
            });
            let joined = self.supervise(&live, handle).await;
            channel.end_turn();
            if let Err(error) = joined {
                if !error.is_cancelled() {
                    failed = Some("the run panicked".into());
                }
                break;
            }
            if live.stop_request().is_some() {
                break;
            }
            let Some(store) = self.app.memory(&live.account) else {
                failed = Some("the memory is locked".into());
                break;
            };
            // The run of the bot failed (provider unavailable, over budget, protocol error).
            if let Some(run) = live.progress.run() {
                if store.bot_run_state(&live.account, run).ok().flatten().as_deref() == Some("failed") {
                    failed = Some(store.autonomy_bot_run_error(&live.account, run).ok().flatten().unwrap_or_else(|| "the run failed".into()));
                    break;
                }
            }
            let now = self.clock.now();
            let scope = vec![live.space.clone()];
            let Ok(detail) = store.ticket_get(&live.account, &scope, &live.card_id, now) else { break };
            let ticket = detail.ticket;
            if ticket.state != TicketState::InProgress || turns >= self.config.max_continuations {
                break;
            }
            // The turn ended and the ticket did not move: say so once.
            turns += 1;
            prompt = task.continuation(ticket.version);
            match channel.begin_turn() {
                Some(token) => cancel = token,
                None => cancel = CancelToken::new(),
            }
        }
        self.finalize(&live, failed);
        channel.end_turn();
    }

    /// Waits for the task of a run, and on every beat looks after it. Drops the task when told to.
    pub(super) async fn supervise(self: &Arc<Self>, live: &Arc<LiveRun>, mut handle: tokio::task::JoinHandle<()>) -> Result<(), tokio::task::JoinError> {
        let mut ticker = tokio::time::interval(self.config.tick.min(std::time::Duration::from_secs(5)));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                joined = &mut handle => return joined,
                _ = ticker.tick() => {
                    if self.housekeeping(live) {
                        handle.abort();
                    }
                }
            }
        }
    }

    /// Heartbeat of a run, lease renewal, live pacing and the switches. Returns true when the
    /// task of the run must be dropped.
    fn housekeeping(&self, live: &LiveRun) -> bool {
        let Some(store) = self.app.memory(&live.account) else { return false };
        let now = self.clock.now();
        let event = live.progress.last_event();
        let moved = live.seen_event.swap(event, Ordering::SeqCst) != event;
        let (input, output) = live.progress.tokens();
        // The record shows the time on the clock of the engine of the loop.
        let _ = store.autonomy_run_touch(live.id, live.progress.run(), if moved { now } else { 0 }, input, output);
        if live.progress.run().is_some() {
            if let Some(child) = store.autonomy_run(&live.account, live.id).ok().flatten() {
                if child.child_pid.is_none() {
                    if let Some(found) = self.board.adopt(&live.harness) {
                        let _ = store.autonomy_run_child(live.id, found.pid, found.start_ticks);
                    }
                }
            }
        }
        if let Some(id) = live.worker {
            let _ = store.autonomy_worker_touch(id, live.progress.run(), if moved { now } else { 0 }, input, output);
        }
        if live.stop_request().is_none() {
            let control = store.autonomy_control(&live.account).ok();
            if control.as_ref().is_some_and(|c| c.killed) || self.kill_file_present() {
                live.stop(Stop { kind: "kill", strike: false, line: "Stopped by the kill switch.".into() }, now);
            } else if let Pace::Stop { reason, .. } = pace_of(&store, &live.account, &live.harness, &live.credential, now, &self.live_usage(), false, &live.space, &self.tree_of(&store, &live.account)) {
                live.stop(Stop { kind: "budget", strike: false, line: format!("Stopped: {reason}.") }, now);
                let _ = store.autonomy_journal(&live.account, now, "budget", &live.card_id, &format!("Run {} stopped: {reason}.", live.id));
            } else if let Some(id) = live.worker {
                // A worker is held to its own budget; it has no lease.
                if let Ok(Some(worker)) = store.autonomy_worker(&live.account, id) {
                    let over = worker.max_tokens.is_some_and(|max| input + output > max);
                    if over {
                        live.stop(Stop { kind: "budget", strike: false, line: format!("Worker {id} used up its token budget.") }, now);
                    } else if worker.outcome == "cancel_requested" {
                        live.stop(Stop { kind: "cancelled", strike: false, line: format!("Worker {id} was cancelled.") }, now);
                    }
                }
            } else {
                // An active run keeps its lease: the same holder claiming again renews it.
                let actor = Actor::Bot(live.space.clone());
                let _ = store.ticket_claim(&live.account, &[live.space.clone()], &live.card_id, &actor, None, now);
            }
        }
        live.force_abort.load(Ordering::SeqCst)
    }

    /// Settles a run: closes the records, writes the ledger, gives the ticket the outcome it earned.
    fn finalize(self: &Arc<Self>, live: &Arc<LiveRun>, failed: Option<String>) {
        let account = live.account.as_str();
        let now = self.clock.now();
        let Some(store) = self.app.memory(account) else {
            self.live.lock().unwrap_or_else(|e| e.into_inner()).remove(&live.id);
            return;
        };
        let (input, output) = live.progress.tokens();
        let actor = Actor::Bot(live.space.clone());
        let scope = vec![live.space.clone()];
        let stop = live.stop_request();
        // The run of the bot: closed here when the task was dropped before it could.
        if let Some(run) = live.progress.run() {
            if store.bot_run_state(account, run).ok().flatten().as_deref() == Some("running") {
                let end = if stop.is_some() { RunEnd::Cancelled } else { RunEnd::Failed };
                let _ = store.bot_run_finish(account, run, end, input, output, Some("interrupted"), now);
            }
        }
        let _ = store.autonomy_run_touch(live.id, live.progress.run(), 0, input, output);
        let _ = store.autonomy_ledger_add(account, live.progress.run(), Some(&live.card_id), Some(&live.space), &live.harness, &live.credential, input, output, now);
        // A harness process that is still around is stopped.
        if let Some(record) = store.autonomy_run(account, live.id).ok().flatten() {
            if let (Some(pid), Some(start_ticks)) = (record.child_pid, record.child_start) {
                let id = procs::ProcessId { pid, start_ticks };
                if procs::state_of(&id) == ProcessState::Alive && (stop.is_some() || failed.is_some()) {
                    tokio::spawn(async move {
                        procs::terminate(&id, std::time::Duration::from_secs(2)).await;
                    });
                }
                self.board.forget(&id);
            }
        }
        let short: String = live.card_id.chars().take(8).collect();
        let ticket = store.ticket_get(account, &scope, &live.card_id, now).ok().map(|detail| detail.ticket);
        let (state, outcome, note) = if let Some(stop) = &stop {
            let still_ours = ticket.as_ref().is_some_and(|t| t.state == TicketState::InProgress);
            if still_ours {
                let _ = store.ticket_comment(account, &scope, &live.card_id, &actor, &format!("[autonomy] The run was stopped ({}). The ticket is open again.", stop.kind), None, now);
                let _ = store.ticket_release(account, &scope, &live.card_id, &actor, None, now);
            }
            if stop.strike {
                let _ = store.autonomy_harness_failure(account, &live.harness, stop.kind, now);
                let strikes = store.autonomy_ticket_strike(account, &live.card_id, stop.kind, now).unwrap_or(0);
                if strikes >= MAX_STRIKES {
                    self.escalate(&store, account, now, &live.space, &live.card_id, "the runs on this ticket kept being stopped");
                }
            }
            (if stop.strike { "failed" } else { "cancelled" }, stop.kind, stop.line.clone())
        } else if let Some(error) = failed {
            let _ = store.ticket_comment(account, &scope, &live.card_id, &actor, "[autonomy] The run failed before it could finish. The ticket is open again.", None, now);
            let _ = store.ticket_release(account, &scope, &live.card_id, &actor, None, now);
            let until = store.autonomy_harness_failure(account, &live.harness, &error, now).unwrap_or(now);
            let strikes = store.autonomy_ticket_strike(account, &live.card_id, "provider_failure", now).unwrap_or(0);
            if strikes >= MAX_STRIKES {
                self.escalate(&store, account, now, &live.space, &live.card_id, "the harness kept failing on this ticket");
            }
            ("failed", "provider_failure", format!("{error} (harness held until {until})"))
        } else {
            match ticket {
                Some(ticket) if ticket.state == TicketState::InProgress => {
                    let _ = store.ticket_comment(
                        account,
                        &scope,
                        &live.card_id,
                        &actor,
                        "[autonomy] The run ended without moving the ticket, even after being told to. The ticket is open again.",
                        None,
                        now,
                    );
                    let _ = store.ticket_release(account, &scope, &live.card_id, &actor, None, now);
                    let strikes = store.autonomy_ticket_strike(account, &live.card_id, "no_transition", now).unwrap_or(0);
                    if strikes >= MAX_STRIKES {
                        self.escalate(&store, account, now, &live.space, &live.card_id, "runs ended without moving the ticket");
                    }
                    ("finished", "no_transition", format!("strike {strikes}"))
                }
                Some(ticket) => {
                    let started = store.autonomy_run(account, live.id).ok().flatten().map_or(0, |run| run.started_at);
                    let commented = ticket.comments.iter().any(|c| c.author == actor.identity() && c.at >= started);
                    if !commented {
                        let text = format!("[autonomy] Run finished: the ticket is now {}. The bot left no result comment.", ticket.state.as_str());
                        let _ = store.ticket_comment(account, &scope, &live.card_id, &actor, &text, None, now);
                    }
                    if ticket.state == TicketState::Waiting {
                        let _ = store.autonomy_ticket_set(
                            account,
                            &live.card_id,
                            &TicketFlags { wake_at: Some(Some(now + WAIT_RECHECK_SECS)), ..Default::default() },
                            now,
                        );
                    }
                    let _ = store.autonomy_ticket_success(&live.card_id, ticket.state.as_str(), now);
                    let _ = store.autonomy_harness_ok(account, &live.harness);
                    ("finished", "transitioned", format!("now {}{}", ticket.state.as_str(), if commented { "" } else { ", no comment" }))
                }
                None => ("finished", "ticket_gone", String::new()),
            }
        };
        let _ = store.autonomy_run_finish(live.id, state, outcome, &note, now);
        let _ = store.autonomy_journal(account, now, "finish", &live.card_id, &format!("Run {} on ticket {short}: {outcome} ({note}).", live.id));
        let _ = store.autonomy_emit(account, "run_finished", &live.card_id, &json!({ "outcome": outcome }), now);
        self.live.lock().unwrap_or_else(|e| e.into_inner()).remove(&live.id);
        // Finish the task, then take the next ticket.
        self.wake();
    }
}
