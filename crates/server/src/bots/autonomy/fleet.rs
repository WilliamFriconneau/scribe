// SPDX-License-Identifier: AGPL-3.0-only
//! The life of the disposable workers: start, supervise, report, dispose.
//!
//! A worker runs through the bot setup of its target folder (harness, model, laws), with its own
//! temporary identity `worker-<id>`, a scratch workspace that exists for its life only, and the
//! tool allow-list and budgets it was created with. It reuses the supervision of the runs: it has
//! a record in `autonomy_runs`, so the watchdog finds it silent or orphaned like any run.
//!
//! When it ends, whatever the cause (done, budget, time to live, kill, failure, orphan), the
//! same steps follow: the result is recorded, attached as a comment to the originating ticket,
//! the manager is woken (the ticket is opened again if it was waiting), the spending goes to the
//! ledger in the pools above, and the scratch workspace is deleted. The result and the transcript
//! stay in the database and the journal.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use arcula_core::bots::autonomy::budgets::Tree;
use arcula_core::bots::autonomy::pacing::Pace;
use arcula_core::bots::autonomy::queue::{NewRun, TicketFlags};
use arcula_core::bots::autonomy::workers::Worker;
use arcula_core::bots::write::RunEnd;
use arcula_core::tickets::Actor;
use arcula_core::Store;
use serde_json::json;

use super::{pace_of, LiveRun, Stop, Supervisor};
use crate::bots::chat::Channel;
use crate::bots::engine::{Engine, Progress};
use crate::bots::provider::CancelToken;

/// Workers running at once in this process, whatever their creators.
const MAX_RUNNING_WORKERS: usize = 6;

fn prompt(worker: &Worker, instructions: &str) -> String {
    let budget = match (worker.max_tokens, worker.max_cost_micro) {
        (Some(tokens), Some(cost)) => format!("{tokens} tokens or {} cost", cost as f64 / 1e6),
        (Some(tokens), None) => format!("{tokens} tokens"),
        (None, Some(cost)) => format!("{} cost", cost as f64 / 1e6),
        (None, None) => "a small budget".to_string(),
    };
    let mut text = format!(
        "You are a disposable worker created by the manager of {creator} for folder {space}. You live for this task only.\n\
         Task: {task}\n\
         Your budget is {budget} and {wall} seconds. Stay inside it: you are stopped when it is used up.\n\
         You have no ticket tools. When you are done, answer with a short report of at most ten lines: what you did, what you found, what is left. \
         The server attaches your report to the ticket and wakes the manager.",
        creator = worker.creator,
        space = worker.space,
        task = worker.task,
        wall = worker.wall_secs,
    );
    if !instructions.trim().is_empty() {
        text.push_str(&format!("\n\nInstructions of your roles:\n{instructions}"));
    }
    text
}

impl Supervisor {
    pub(crate) fn scratch_dir(&self, id: i64) -> Option<PathBuf> {
        self.app.db_path.parent().map(|dir| dir.join("autonomy").join("workers").join(id.to_string()))
    }

    fn live_worker(&self, id: i64) -> Option<Arc<LiveRun>> {
        self.live_runs().into_iter().find(|run| run.worker == Some(id))
    }

    /// Disposes, expires, cancels and starts workers. One call per pass.
    pub(super) fn workers_pass(self: &Arc<Self>, store: &Store, account: &str, now: i64, tree: &Tree, paused: bool) -> Result<(), String> {
        let e = |error: arcula_core::Error| error.to_string();
        for worker in store.autonomy_workers_to_dispose(account).map_err(e)? {
            self.dispose(store, account, &worker, now);
        }
        for worker in store.autonomy_workers_expired(account, now).map_err(e)? {
            match self.live_worker(worker.id) {
                Some(run) => run.stop(Stop { kind: "expired", strike: false, line: format!("Worker {} ran out of time.", worker.id) }, now),
                None => {
                    let outcome = if worker.state == "created" { "expired" } else { "orphaned" };
                    self.report_worker(store, account, &worker, outcome, "", now);
                }
            }
        }
        for worker in store.autonomy_workers_running(account).map_err(e)? {
            if worker.outcome == "cancel_requested" {
                if let Some(run) = self.live_worker(worker.id) {
                    run.stop(Stop { kind: "cancelled", strike: false, line: format!("Worker {} was cancelled.", worker.id) }, now);
                }
            } else if self.live_worker(worker.id).is_none() && worker.owner_pid.is_some() {
                // A running worker that this process has no task for: its owner is gone or lost it.
                let ours = self.me.is_some_and(|me| worker.owner_pid == Some(me.pid) && worker.owner_start == Some(me.start_ticks));
                let dead = ours || Self::liveness(worker.owner_pid, worker.owner_start) == arcula_core::bots::autonomy::watchdog::Liveness::Dead;
                if dead {
                    self.report_worker(store, account, &worker, "orphaned", "", now);
                }
            }
        }
        if paused {
            return Ok(());
        }
        let mut running = self.live_runs().iter().filter(|run| run.worker.is_some()).count();
        let live = self.live_usage();
        for worker in store.autonomy_workers(account, false).map_err(e)?.into_iter().rev().filter(|w| w.state == "created") {
            if running >= MAX_RUNNING_WORKERS {
                break;
            }
            let pace = pace_of(store, account, &worker.harness, "", now, &live, true, &worker.space, tree);
            if let Pace::Stop { reason, .. } = pace {
                self.note_once(store, account, now, "pacing", &format!("worker:{}", worker.id), &format!("Worker {} waits: {reason}.", worker.id));
                continue;
            }
            let owner = self.me.map(|me| (me.pid, me.start_ticks));
            let Some(started) = store.autonomy_worker_start(account, worker.id, owner, now).map_err(e)? else { continue };
            match self.start_worker(store, account, &started, now) {
                Ok(()) => running += 1,
                Err(error) => self.report_worker(store, account, &started, "failed", &error, now),
            }
        }
        Ok(())
    }

    fn start_worker(self: &Arc<Self>, store: &Store, account: &str, worker: &Worker, now: i64) -> Result<(), String> {
        if let Some(dir) = self.scratch_dir(worker.id) {
            std::fs::create_dir_all(dir.join("tmp")).map_err(|error| format!("the scratch workspace could not be made: {}", error.kind()))?;
        }
        let name = format!("worker-{}", worker.id);
        let owner = self.me.map(|me| (me.pid, me.start_ticks));
        let run_id = store
            .autonomy_run_start(account, &NewRun { space: &worker.space, card_id: &name, harness: &worker.harness, credential: "", holder: &name, owner }, now)
            .map_err(|error| error.to_string())?;
        let cancel = CancelToken::new();
        let live = Arc::new(LiveRun {
            id: run_id,
            account: account.to_string(),
            space: worker.space.clone(),
            card_id: name,
            harness: worker.harness.clone(),
            credential: String::new(),
            progress: Arc::new(Progress::starting_at(arcula_core::now())),
            cancel: Mutex::new(cancel.clone()),
            stop: Mutex::new(None),
            stop_at: AtomicI64::new(0),
            force_abort: AtomicBool::new(false),
            seen_event: AtomicI64::new(0),
            worker: Some(worker.id),
            ledger_card: worker.ticket.clone().unwrap_or_default(),
        });
        self.live.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id, live.clone());
        let _ = store.autonomy_journal(account, now, "worker", &worker.id.to_string(), &format!("Worker {} started in {} with {}.", worker.id, worker.space, worker.harness));
        let this = self.clone();
        let worker = worker.clone();
        tokio::spawn(async move { this.drive_worker(live, worker, cancel).await });
        Ok(())
    }

    async fn drive_worker(self: Arc<Self>, live: Arc<LiveRun>, worker: Worker, cancel: CancelToken) {
        let mut failed = None;
        let channel = Arc::new(Channel::new());
        match Engine::new(self.chat.clone(), self.app.clone(), channel, &live.account, cancel) {
            Err(unavailable) => failed = Some(unavailable.0),
            Ok(engine) => {
                let mut options = json!({ "mode": "exec", "role": "worker" });
                if !worker.tools.is_empty() {
                    options["tools"] = json!(worker.tools);
                }
                let engine = engine.with_progress(live.progress.clone()).with_worker(worker.id, options);
                let text = prompt(&worker, "");
                let space = worker.space.clone();
                let handle = tokio::spawn(async move {
                    let mut engine = engine;
                    engine.task(&space, &text).await;
                });
                if let Err(error) = self.supervise(&live, handle).await {
                    if !error.is_cancelled() {
                        failed = Some("the run panicked".into());
                    }
                } else if let Some(store) = self.app.memory(&live.account) {
                    if let Some(run) = live.progress.run() {
                        if store.bot_run_state(&live.account, run).ok().flatten().as_deref() == Some("failed") {
                            failed = Some(store.autonomy_bot_run_error(&live.account, run).ok().flatten().unwrap_or_else(|| "the run failed".into()));
                        }
                    }
                }
            }
        }
        self.finalize_worker(&live, &worker, failed);
    }

    /// Settles the run of a worker, then reports and disposes it.
    fn finalize_worker(self: &Arc<Self>, live: &Arc<LiveRun>, worker: &Worker, failed: Option<String>) {
        let account = live.account.as_str();
        let now = self.clock.now();
        if let Some(store) = self.app.memory(account) {
            let (input, output) = live.progress.tokens();
            let stop = live.stop_request();
            if let Some(run) = live.progress.run() {
                if store.bot_run_state(account, run).ok().flatten().as_deref() == Some("running") {
                    let end = if stop.is_some() { RunEnd::Cancelled } else { RunEnd::Failed };
                    let _ = store.bot_run_finish(account, run, end, input, output, Some("interrupted"), now);
                }
            }
            let _ = store.autonomy_worker_touch(worker.id, live.progress.run(), 0, input, output);
            let _ = store.autonomy_run_touch(live.id, live.progress.run(), 0, input, output);
            let _ = store.autonomy_ledger_add(
                account,
                live.progress.run(),
                (!live.ledger_card.is_empty()).then_some(live.ledger_card.as_str()),
                Some(&worker.space),
                &live.harness,
                "",
                input,
                output,
                now,
            );
            let outcome = match (&stop, &failed) {
                (Some(stop), _) => stop.kind,
                (None, Some(_)) => "failed",
                (None, None) => "done",
            };
            let result = match (&failed, live.progress.run()) {
                (Some(error), _) => error.clone(),
                (None, Some(run)) => store.autonomy_bot_run_text(account, run).unwrap_or_default(),
                (None, None) => String::new(),
            };
            let _ = store.autonomy_run_finish(live.id, if stop.is_some() || failed.is_some() { "failed" } else { "finished" }, outcome, "", now);
            let fresh = store.autonomy_worker(account, worker.id).ok().flatten().unwrap_or_else(|| worker.clone());
            self.report_worker(&store, account, &fresh, outcome, &result, now);
        }
        self.live.lock().unwrap_or_else(|e| e.into_inner()).remove(&live.id);
        self.wake();
    }

    /// Records the result, attaches it to the originating ticket, wakes the manager and disposes
    /// the worker. Whoever reports first does it; the others find it done.
    pub(crate) fn report_worker(&self, store: &Store, account: &str, worker: &Worker, outcome: &str, result: &str, now: i64) {
        if !store.autonomy_worker_report(worker.id, outcome, result, now).unwrap_or(false) {
            return;
        }
        let _ = store.autonomy_journal(
            account,
            now,
            "worker",
            &worker.id.to_string(),
            &format!("Worker {} reported ({outcome}): {}", worker.id, result.chars().take(120).collect::<String>().replace('\n', " ")),
        );
        if let Some(ticket) = &worker.ticket {
            let space: Option<String> = store.card(account, ticket, now).ok().flatten().map(|card| card.space);
            if let Some(space) = space {
                let text: String = format!("Worker {} report ({outcome}): {}", worker.id, if result.trim().is_empty() { "no result" } else { result.trim() }).chars().take(580).collect();
                let _ = store.ticket_comment(account, &[space], ticket, &Actor::Bot(format!("worker-{}", worker.id)), &text, None, now);
                // The manager is woken: a waiting ticket opens again at the next pass.
                let _ = store.autonomy_ticket_set(account, ticket, &TicketFlags { wake_at: Some(Some(now)), ..Default::default() }, now);
            }
        }
        let _ = store.autonomy_emit(account, "run_finished", &format!("worker-{}", worker.id), &json!({ "worker": worker.id, "outcome": outcome }), now);
        if let Ok(Some(fresh)) = store.autonomy_worker(account, worker.id) {
            self.dispose(store, account, &fresh, now);
        }
    }

    /// Deletes the scratch workspace and marks the worker disposed.
    fn dispose(&self, store: &Store, account: &str, worker: &Worker, now: i64) {
        if let Some(dir) = self.scratch_dir(worker.id) {
            let _ = std::fs::remove_dir_all(&dir);
            if dir.exists() {
                // Not deleted: it stays `reported` and the next pass tries again.
                return;
            }
        }
        if store.autonomy_worker_dispose(worker.id, now).unwrap_or(false) {
            let _ = store.autonomy_journal(account, now, "worker", &worker.id.to_string(), &format!("Worker {} disposed: workspace deleted, result kept.", worker.id));
        }
    }
}
