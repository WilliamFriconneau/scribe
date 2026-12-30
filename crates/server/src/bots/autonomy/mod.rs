// SPDX-License-Identifier: AGPL-3.0-only
//! The autonomy engine of the bots module: work keeps moving without anyone prompting it
//! (#217, #251, #225). Documented in `docs/bots-autonomy.md`.
//!
//! The rules and the tables are in `arcula_core::bots::autonomy`. This module runs them, inside
//! the server process, with no external cron:
//!
//! - [`Supervisor::run_loop`] wakes every [`Config::tick`] (or at once when a run ends or a
//!   webhook comes in) and calls [`Supervisor::pass`] for each account.
//! - A pass does, in this order: the kill switch; release of expired leases; the watchdog;
//!   the sources and the due triggers; the wake-up of waiting tickets; the start of runs under
//!   the caps and the pacing; the heartbeat.
//! - A run ([`worker`]) claims the ticket, runs the bot of the folder in the sandbox of its
//!   harness with the laws of the folder and the ticket as the task, and must end with a state
//!   change and a short result comment. Then the next ticket is taken.
//!
//! State lives in the database, so a restart loses nothing: runs that the dead process left
//! are found orphaned by pid and start time, their tickets are released, triggers that came
//! due meanwhile are caught up according to their policy.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arcula_core::bots::autonomy::budgets::Tree as FolderTree;
use arcula_core::bots::autonomy::control::Control;
use arcula_core::bots::autonomy::modes::Mode;
use arcula_core::bots::autonomy::pacing::{DbQuota, LiveUsage, Pace};
use arcula_core::bots::autonomy::queue::RunRecord;
use arcula_core::bots::autonomy::schedule::Fired;
use arcula_core::bots::autonomy::watchdog::{assess_runs, assess_tickets, Action, Finding, Liveness, Policy, RunView};
use arcula_core::bots::autonomy::Clock;
use arcula_core::tickets::{Actor, Extras, TicketState};
use arcula_core::Store;
use serde_json::json;
use tokio::sync::Notify;

use super::chat::ChatHub;
use super::engine::Progress;
use super::perimeter::Tree;
use super::provider::supervisor::{self, ProcessId, ProcessState};
use super::provider::CancelToken;
use crate::App;

pub mod cli;
pub mod goals;
mod fleet;
pub mod routes;
pub mod tools;
mod worker;

/// Environment variable that switches the loop on. Off unless set: compiling the module and
/// switching the bots on do not start any autonomous work by themselves.
pub const ENV_AUTONOMY: &str = "ARCULA_BOTS_AUTONOMY";
/// A file by this name in the instance directory is the kill switch of the owner at the shell.
pub const KILL_FILE: &str = "autonomy.kill";

/// Whether the environment asks for the loop.
pub fn enabled_in(lookup: impl Fn(&str) -> Option<String>) -> bool {
    lookup(ENV_AUTONOMY)
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

/// Settings of the loop.
#[derive(Clone, Debug)]
pub struct Config {
    /// Longest wait between two passes, and the beat of the supervision of a run.
    pub tick: Duration,
    /// The limits of the watchdog.
    pub policy: Policy,
    /// Time a run is given to stop after it was asked to, before its task is dropped, in seconds.
    pub cancel_grace_secs: i64,
    /// Extra turns given to a run that ended without moving its ticket.
    pub max_continuations: u32,
    /// The kill file, if any.
    pub kill_file: Option<PathBuf>,
}

impl Config {
    /// The settings of a server whose database is at `app.db_path`.
    pub fn standard(app: &App) -> Self {
        Config {
            tick: Duration::from_secs(10),
            policy: Policy::default(),
            cancel_grace_secs: 30,
            max_continuations: 1,
            kill_file: app.db_path.parent().map(|dir| dir.join(KILL_FILE)),
        }
    }
}

/// Why a run is being stopped, and what follows.
#[derive(Clone, Debug)]
pub struct Stop {
    /// `no_event`, `timeout`, `child_dead`, `lease_lost`, `kill`, `budget`.
    pub kind: &'static str,
    /// Give the ticket back and count a strike (a run that hung), or just leave it (a switch).
    pub strike: bool,
    pub line: String,
}

/// A run of this process, as the watchdog and the status see it.
pub struct LiveRun {
    pub id: i64,
    pub account: String,
    pub space: String,
    pub card_id: String,
    pub harness: String,
    pub credential: String,
    pub(crate) progress: Arc<Progress>,
    pub(crate) cancel: Mutex<CancelToken>,
    stop: Mutex<Option<Stop>>,
    stop_at: AtomicI64,
    force_abort: AtomicBool,
    /// Last `Progress::last_event` value that was copied to the record.
    seen_event: AtomicI64,
    /// The disposable worker this run is, if it is one.
    pub(crate) worker: Option<i64>,
    /// The ticket the spending is booked on in the ledger (the originating ticket of a worker).
    pub(crate) ledger_card: String,
}

impl LiveRun {
    fn stop_request(&self) -> Option<Stop> {
        self.stop.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Asks the run to stop, once: the first reason stays.
    pub fn stop(&self, stop: Stop, now: i64) {
        let mut slot = self.stop.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Some(stop);
            self.stop_at.store(now, Ordering::SeqCst);
        }
        drop(slot);
        self.cancel.lock().unwrap_or_else(|e| e.into_inner()).cancel();
    }
}

/// Child processes that harness adapters report, so that the watchdog can tell a dead
/// harness from a quiet one and stop one that hangs. Best effort: a harness that does not
/// report is supervised by silence alone.
#[derive(Default)]
pub struct ChildBoard {
    entries: Mutex<Vec<(String, ProcessId, bool)>>,
}

impl ChildBoard {
    /// A harness started a process.
    pub fn report(&self, harness: &str, id: ProcessId) {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).push((harness.to_string(), id, false));
    }

    /// Hands the oldest process of a harness that no run has claimed yet.
    fn adopt(&self, harness: &str) -> Option<ProcessId> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|(_, id, claimed)| *claimed || supervisor::state_of(id) != ProcessState::Dead);
        let entry = entries.iter_mut().find(|(name, _, claimed)| name == harness && !*claimed)?;
        entry.2 = true;
        Some(entry.1)
    }

    fn forget(&self, id: &ProcessId) {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, known, _)| known != id);
    }
}

/// What one pass did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    pub started: usize,
    pub findings: usize,
    pub fired: usize,
    pub woken: usize,
    pub note: String,
}

/// The loop and what it needs.
pub struct Supervisor {
    pub(crate) app: App,
    pub(crate) chat: Arc<ChatHub>,
    pub(crate) config: Config,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) live: Mutex<HashMap<i64, Arc<LiveRun>>>,
    pub(crate) wake: Notify,
    pub(crate) board: ChildBoard,
    pub(crate) me: Option<ProcessId>,
    /// The tree of folders per account, with the sequence of the event journal it was read at.
    trees: Mutex<HashMap<String, (i64, FolderTree)>>,
    /// Last note per key, so that a condition that lasts is journaled once.
    noted: Mutex<HashMap<String, String>>,
}

impl Supervisor {
    pub fn new(app: App, chat: Arc<ChatHub>, config: Config, clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Supervisor {
            app,
            chat,
            config,
            clock,
            live: Mutex::new(HashMap::new()),
            wake: Notify::new(),
            board: ChildBoard::default(),
            me: supervisor::identify(std::process::id()),
            trees: Mutex::new(HashMap::new()),
            noted: Mutex::new(HashMap::new()),
        })
    }

    /// Where harness adapters report their processes.
    pub fn children(&self) -> &ChildBoard {
        &self.board
    }

    /// Asks the loop to look again now (a run ended, a webhook came in).
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub fn live_count(&self) -> usize {
        self.live.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub(crate) fn live_runs(&self) -> Vec<Arc<LiveRun>> {
        self.live.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect()
    }

    /// Waits until no run of this process is going, or the time is up. For tests and shutdown.
    pub async fn wait_idle(&self, timeout: Duration) -> bool {
        let end = tokio::time::Instant::now() + timeout;
        while self.live_count() > 0 {
            if tokio::time::Instant::now() >= end {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    }

    fn accounts(&self) -> Vec<String> {
        self.app.store.lock().ok().and_then(|store| store.accounts().ok()).unwrap_or_default()
    }

    fn kill_file_present(&self) -> bool {
        self.config.kill_file.as_ref().is_some_and(|path| path.exists())
    }

    /// Notes a line in the journal only when it differs from the last one under the same key.
    fn note_once(&self, store: &Store, account: &str, now: i64, kind: &str, key: &str, line: &str) {
        let mut noted = self.noted.lock().unwrap_or_else(|e| e.into_inner());
        if noted.get(key).is_some_and(|last| last == line) {
            return;
        }
        noted.insert(key.to_string(), line.to_string());
        drop(noted);
        let _ = store.autonomy_journal(account, now, kind, key, line);
    }

    /// The tree of folders of an account, read again only when the event journal moved.
    pub(crate) fn tree_of(&self, store: &Store, account: &str) -> FolderTree {
        let seq = store.autonomy_events_seq(account).unwrap_or(-1);
        let mut trees = self.trees.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((known, tree)) = trees.get(account) {
            if *known == seq {
                return tree.clone();
            }
        }
        let tree = store.state().map(|memory| super::api::visible(&memory, account)).unwrap_or_default();
        trees.insert(account.to_string(), (seq, tree.clone()));
        tree
    }

    fn clear_note(&self, key: &str) {
        self.noted.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }

    /// The loop. It never returns; a pass that fails is journaled and the loop goes on.
    pub async fn run_loop(self: Arc<Self>) {
        loop {
            for account in self.accounts() {
                self.pass(&account).await;
            }
            tokio::select! {
                _ = self.wake.notified() => {}
                _ = tokio::time::sleep(self.config.tick) => {}
            }
        }
    }

    /// One pass for one account. Never panics on a store error: it is journaled.
    pub async fn pass(self: &Arc<Self>, account: &str) -> PassReport {
        let Some(store) = self.app.memory(account) else {
            return PassReport { note: "the memory is locked".into(), ..PassReport::default() };
        };
        // A bot that was never set up means nothing to do for this account.
        if store.bots_of(account).map(|bots| bots.is_empty()).unwrap_or(true) {
            return PassReport { note: "no bots".into(), ..PassReport::default() };
        }
        // Runs that a previous process left `running` are closed first, once, before any new run.
        self.chat.sweep(&self.app, account);
        let now = self.clock.now();
        let mut report = PassReport::default();
        match self.pass_inner(&store, account, now, &mut report) {
            Ok(()) => {}
            Err(error) => {
                tracing::warn!(%error, "bots: autonomy pass failed");
                report.note = format!("pass failed: {error}");
                let _ = store.autonomy_journal(account, now, "error", "", &report.note);
            }
        }
        self.beat(&store, account, now, &report);
        report
    }

    fn beat(&self, store: &Store, account: &str, now: i64, report: &PassReport) {
        let note = if report.note.is_empty() {
            format!("started {}, running {}", report.started, self.live_count())
        } else {
            report.note.clone()
        };
        // The heartbeat is written when it says something new or a minute went by.
        let control = store.autonomy_control(account).ok();
        let fresh = control.as_ref().is_some_and(|c| c.last_tick_at.is_some_and(|at| now - at < 30) && c.last_tick_note == note);
        if !fresh {
            let _ = store.autonomy_heartbeat(account, now, &note);
        }
    }

    fn pass_inner(self: &Arc<Self>, store: &Store, account: &str, now: i64, report: &mut PassReport) -> Result<(), String> {
        let e = |error: arcula_core::Error| error.to_string();
        let control = store.autonomy_control(account).map_err(e)?;
        // 1. The kill switch: the row, or the file at the shell.
        if control.killed || self.kill_file_present() {
            for run in self.live_runs().into_iter().filter(|run| run.account == account) {
                run.stop(Stop { kind: "kill", strike: false, line: "Stopped by the kill switch.".into() }, now);
            }
            report.note = "kill switch set".into();
            self.note_once(store, account, now, "control", "kill", "Kill switch set: no run starts and every run is stopped.");
            self.enforce_grace(store, account, now);
            return Ok(());
        }
        self.clear_note("kill");
        // 2. Leases that ran out go back to open.
        let reaped = store.ticket_reap(account, now).map_err(|error| format!("{error:?}"))?;
        if reaped > 0 {
            store.autonomy_journal(account, now, "lease", "", &format!("Released {reaped} expired lease(s).")).map_err(e)?;
        }
        store.autonomy_ensure_defaults(account, now).map_err(e)?;
        let tree = self.tree_of(store, account);
        store.autonomy_modes_refresh(account, &tree).map_err(e)?;
        // 3. The watchdog.
        report.findings = self.watchdog(store, account, now, &control)?;
        // 4. Sources and triggers.
        store.autonomy_poll_sources(account, now).map_err(e)?;
        for fired in store.autonomy_triggers_due(account, now).map_err(e)? {
            report.fired += 1;
            self.apply_trigger(store, account, now, &fired, &tree)?;
        }
        // 5. Waiting tickets whose wake-up time has come.
        report.woken = store.autonomy_wake_sweep(account, now).map_err(e)?.len();
        store.autonomy_goals_refresh(account, now).map_err(e)?;
        // 6. Disposable workers: dispose, expire, start.
        self.workers_pass(store, account, now, &tree, control.paused)?;
        // 7. Start runs.
        report.started = self.start_runs(store, account, now, &control, &tree)?;
        Ok(())
    }

    fn apply_trigger(&self, store: &Store, account: &str, now: i64, fired: &Fired, _tree: &FolderTree) -> Result<(), String> {
        if fired.action == "planning" {
            // The plan bots get a planning pass; a trigger that names a folder gets it for that folder, whatever its mode.
            let folders: Vec<String> = match &fired.space {
                Some(space) => vec![space.clone()],
                None => store
                    .autonomy_modes(account)
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .filter(|row| row.mode == Mode::Plan)
                    .map(|row| row.space)
                    .collect(),
            };
            match store.autonomy_fire_planning(account, &folders, 3600, now) {
                Ok(made) if !made.is_empty() => {}
                Ok(_) => {}
                Err(error) => {
                    let _ = store.autonomy_journal(account, now, "trigger", &fired.name, &format!("Trigger {} could not make its planning pass: {error}.", fired.name));
                }
            }
        }
        if fired.action == "ticket" {
            match store.autonomy_fire_ticket(account, fired, now) {
                Ok(Some(id)) => {
                    let _ = store.autonomy_journal(account, now, "trigger", &fired.name, &format!("Trigger {} created ticket {}.", fired.name, id.chars().take(8).collect::<String>()));
                }
                Ok(None) => {}
                Err(error) => {
                    let _ = store.autonomy_journal(account, now, "trigger", &fired.name, &format!("Trigger {} could not create its ticket: {error}.", fired.name));
                }
            }
        }
        Ok(())
    }

    fn liveness(pid: Option<u32>, start: Option<u64>) -> Liveness {
        let (Some(pid), Some(start_ticks)) = (pid, start) else { return Liveness::Unknown };
        match supervisor::state_of(&ProcessId { pid, start_ticks }) {
            ProcessState::Alive => Liveness::Alive,
            ProcessState::Dead => Liveness::Dead,
            ProcessState::Unknown => Liveness::Unknown,
        }
    }

    /// Applies the watchdog rules. Returns the number of findings.
    fn watchdog(self: &Arc<Self>, store: &Store, account: &str, now: i64, _control: &Control) -> Result<usize, String> {
        let policy = self.config.policy;
        let records = store.autonomy_live_runs(account).map_err(|error| error.to_string())?;
        let mut views = Vec::new();
        let live_ids: Vec<i64> = self.live.lock().unwrap_or_else(|e| e.into_inner()).keys().copied().collect();
        for run in records {
            let ours = self.me.is_some_and(|me| run.owner_pid == Some(me.pid) && run.owner_start == Some(me.start_ticks));
            // A record this process owns but no longer has a task for can never finish.
            let owner = if ours && !live_ids.contains(&run.id) { Liveness::Dead } else { Self::liveness(run.owner_pid, run.owner_start) };
            let child = Self::liveness(run.child_pid, run.child_start);
            let lease_expires = if run.holder.starts_with("worker-") {
                Some(i64::MAX)
            } else {
                store.autonomy_lease_of(&run.card_id, &run.holder, now).map_err(|error| error.to_string())?
            };
            views.push(RunView { run, owner, child, lease_expires });
        }
        let mut findings = assess_runs(&views, now, &policy);
        let stranded = store.autonomy_stranded(account, now).map_err(|error| error.to_string())?;
        let troubled = store.autonomy_troubled(account).map_err(|error| error.to_string())?;
        findings.extend(assess_tickets(&stranded, &troubled, now, &policy));
        for finding in &findings {
            let _ = store.autonomy_journal(account, now, finding.kind, &finding.card_id, &finding.line);
            self.apply(store, account, now, finding, &views);
        }
        self.enforce_grace(store, account, now);
        Ok(findings.len())
    }

    /// A run that was asked to stop and did not is dropped after the grace time.
    fn enforce_grace(&self, store: &Store, account: &str, now: i64) {
        for run in self.live_runs().into_iter().filter(|run| run.account == account) {
            if run.stop_request().is_some() && now - run.stop_at.load(Ordering::SeqCst) >= self.config.cancel_grace_secs && !run.force_abort.swap(true, Ordering::SeqCst) {
                let _ = store.autonomy_journal(account, now, "abort", &run.card_id, &format!("Run {} did not stop when asked: its task is dropped.", run.id));
            }
        }
    }

    fn apply(self: &Arc<Self>, store: &Store, account: &str, now: i64, finding: &Finding, views: &[RunView]) {
        let live = finding.run_id.and_then(|id| self.live.lock().unwrap_or_else(|e| e.into_inner()).get(&id).cloned());
        let actor = Actor::Bot(finding.space.clone());
        let scope = vec![finding.space.clone()];
        match finding.action {
            Action::Restart | Action::Cancel => {
                let stop = Stop { kind: finding.kind, strike: finding.action == Action::Restart, line: finding.line.clone() };
                match live {
                    Some(run) => run.stop(stop, now),
                    None => {
                        if let Some(view) = views.iter().find(|view| Some(view.run.id) == finding.run_id) {
                            self.close_record(store, account, now, &view.run, "failed", finding.kind, stop.strike);
                        }
                    }
                }
            }
            Action::Orphan => {
                if let Some(view) = views.iter().find(|view| Some(view.run.id) == finding.run_id) {
                    self.close_record(store, account, now, &view.run, "orphaned", "orphaned", false);
                }
            }
            Action::Release => {
                let _ = store.ticket_release(account, &scope, &finding.card_id, &actor, None, now);
            }
            Action::Escalate => {
                self.escalate(store, account, now, &finding.space, &finding.card_id, "the same ticket kept failing");
            }
        }
    }

    /// Closes the record of a run whose process is gone: stops a surviving child, closes the
    /// run of the bot, releases the ticket, counts a strike.
    fn close_record(&self, store: &Store, account: &str, now: i64, run: &RunRecord, state: &str, outcome: &str, strike: bool) {
        // Whoever closes the record first does the rest: a run that finished meanwhile is left alone.
        if !store.autonomy_run_finish(run.id, state, outcome, "closed by the watchdog", now).unwrap_or(false) {
            return;
        }
        if let (Some(pid), Some(start_ticks)) = (run.child_pid, run.child_start) {
            let id = ProcessId { pid, start_ticks };
            if supervisor::state_of(&id) == ProcessState::Alive {
                tokio::spawn(async move {
                    supervisor::terminate(&id, Duration::from_secs(2)).await;
                });
            }
        }
        if let Some(bot_run) = run.bot_run_id {
            if store.bot_run_state(account, bot_run).ok().flatten().as_deref() == Some("running") {
                let _ = store.bot_run_finish(account, bot_run, arcula_core::bots::write::RunEnd::Failed, run.input_tokens, run.output_tokens, Some("interrupted"), now);
            }
        }
        if let Some(id) = run.holder.strip_prefix("worker-").and_then(|id| id.parse::<i64>().ok()) {
            // The run of a disposable worker: report it as orphaned, and delete its workspace.
            if let Ok(Some(worker)) = store.autonomy_worker(account, id) {
                self.report_worker(store, account, &worker, "orphaned", "", now);
            }
            self.wake();
            return;
        }
        let actor = Actor::Bot(run.space.clone());
        let _ = store.ticket_release(account, &[run.space.clone()], &run.card_id, &actor, None, now);
        if strike {
            let strikes = store.autonomy_ticket_strike(account, &run.card_id, outcome, now).unwrap_or(0);
            if strikes >= arcula_core::bots::autonomy::queue::MAX_STRIKES {
                self.escalate(store, account, now, &run.space, &run.card_id, "the runs on this ticket kept being stopped");
            }
        }
        let _ = store.autonomy_emit(account, "run_finished", &run.card_id, &json!({ "outcome": outcome }), now);
        self.wake();
    }

    /// Hands a ticket up: to the person (`needs_you` with the reason as the question) and, when
    /// the folder has a parent, as a new ticket in the parent folder.
    pub(crate) fn escalate(&self, store: &Store, account: &str, now: i64, space: &str, card_id: &str, why: &str) {
        let actor = Actor::Bot(space.to_string());
        let scope = vec![space.to_string()];
        let _ = store.ticket_release(account, &scope, card_id, &actor, None, now);
        let Ok(detail) = store.ticket_get(account, &scope, card_id, now) else { return };
        let ticket = detail.ticket;
        if ticket.state == TicketState::Done {
            return;
        }
        let question = format!("Autonomous work stopped on this ticket: {why}. What should happen next?");
        let moved = store.ticket_transition(
            account,
            &scope,
            card_id,
            TicketState::NeedsYou,
            ticket.version,
            &actor,
            &Extras { question: Some(&question), ..Extras::default() },
            now,
        );
        let parent = store.state().ok().and_then(|memory| {
            let tree = Tree::new(&super::api::visible(&memory, account));
            tree.parent_of(space).map(str::to_string)
        });
        let mut line = format!("Escalated ticket {} from {space} to the person.", card_id.chars().take(8).collect::<String>());
        if let Some(parent) = parent {
            let title = format!("Escalated from {space}: {}", ticket.title);
            let body = format!("Ticket {card_id} in {space} could not be finished by autonomous work: {why}. See its comments and journal.");
            let made = store.ticket_create(account, &[parent.clone()], &parent, &title.chars().take(200).collect::<String>(), &body, None, &actor, now);
            if made.is_ok() {
                line = format!("Escalated ticket {} from {space} to {parent} and to the person.", card_id.chars().take(8).collect::<String>());
            }
        }
        if moved.is_ok() {
            let _ = store.autonomy_ticket_reset(card_id, now);
            let _ = store.autonomy_journal(account, now, "escalate", card_id, &line);
            let _ = store.bot_audit(account, space, None, "autonomy_escalation", card_id, &json!({ "why": why }), now);
        }
    }

    fn live_usage(&self) -> Vec<LiveUsage> {
        self.live_runs()
            .iter()
            .map(|run| {
                let (input_tokens, output_tokens) = run.progress.tokens();
                LiveUsage { space: run.space.clone(), harness: run.harness.clone(), credential: run.credential.clone(), input_tokens, output_tokens }
            })
            .collect()
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn pace_of(store: &Store, account: &str, harness: &str, credential: &str, now: i64, live: &[LiveUsage], holds: bool, space: &str, tree: &FolderTree) -> Pace {
    let source = DbQuota { store, account };
    let account_caps = store
        .autonomy_pace(account, harness, credential, now, live, Some(&source), holds)
        .unwrap_or_else(|error| Pace::Stop { reason: format!("pacing could not be read: {error}"), until: None });
    // The pools of the folder and of the folders above it: a hard stop reaches the subtree that is over its cap.
    let pools = store
        .autonomy_budget_pace(account, tree, space, now, live)
        .unwrap_or_else(|error| Pace::Stop { reason: format!("budgets could not be read: {error}"), until: None });
    arcula_core::bots::autonomy::pacing::worst([account_caps, pools])
}
