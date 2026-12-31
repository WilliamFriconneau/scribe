// SPDX-License-Identifier: AGPL-3.0-only
//! The autonomy engine end to end, on a throwaway instance with invented data and no model: a
//! scripted provider named `demo` plays the bots. It drains a queue unattended, survives a
//! simulated restart, stops hung providers, escalates tickets that go round in circles, obeys the
//! caps and the kill switch, and serves the Veilleur and its routes.
#![cfg(all(feature = "bots", target_os = "linux"))]

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arcula_core::bots::autonomy::pacing::Period;
use arcula_core::bots::autonomy::SystemClock;
use arcula_core::tickets::{Actor, Ticket, TicketState};
use arcula_core::{EventKind, Store};
use arcula_server::bots::autonomy::{Config, Supervisor};
use arcula_server::bots::provider::supervisor::{self as procs, ProcessId, ProcessState};
use arcula_server::bots::provider::{
    BoxFuture, CancelToken, ErrorCode, Event, NoRedaction, Provider, ProviderError, Redactor, Session, SessionRequest, StopReason, Turn,
    Usage, UsageReport, UserMessage,
};
use arcula_server::bots::{ChatHub, Engine, Runtime};
use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Method, Request};
use http_body_util::BodyExt;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tower::ServiceExt;

const A: &str = "alice";
const SPACES: [&str; 4] = ["assistants", "dev", "ops", "lab"];

// ---- the scripted provider ------------------------------------------------------------

/// What every session of the provider shares.
struct Shared {
    tokens: (u64, u64),
    /// Tickets whose title says `stubborn`: their runs never move them.
    stubborn: Mutex<HashSet<String>>,
    /// Processes started by hung runs, for the test to hand to the watchdog.
    children: Mutex<Vec<ProcessId>>,
}

/// Plays a bot from the task it is given. It never calls a model.
struct ScriptedProvider(Arc<Shared>);

fn scripted(tokens: (u64, u64)) -> (Arc<ScriptedProvider>, Arc<Shared>) {
    let shared = Arc::new(Shared { tokens, stubborn: Mutex::new(HashSet::new()), children: Mutex::new(Vec::new()) });
    (Arc::new(ScriptedProvider(shared.clone())), shared)
}

fn number_after(text: &str, marker: &str) -> i64 {
    text.split(marker).nth(1).and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse().ok()).unwrap_or(0)
}

fn word_after(text: &str, marker: &str) -> String {
    text.split(marker).nth(1).and_then(|rest| rest.split_whitespace().next()).unwrap_or("").to_string()
}

enum Plan {
    Events(Vec<Event>),
    Hang,
}

impl Shared {
    fn plan(&self, text: &str) -> Plan {
        let usage = Event::Usage(Usage { input_tokens: self.tokens.0, output_tokens: self.tokens.1, cached_input_tokens: None });
        let done = Event::Done { stop: StopReason::EndTurn };
        let call = |id: &str, name: &str, input: Value| Event::ToolCall { id: id.into(), name: name.into(), input };
        if let Some(ticket) = text.strip_prefix("claim ") {
            return Plan::Events(vec![call("k1", "ticket_claim", json!({ "ticket": ticket.trim() })), usage, done]);
        }
        if text.starts_with("spawn") {
            return Plan::Events(vec![
                call("w1", "worker_spawn", json!({ "space": "dev", "task": "look", "max_tokens": 100, "wall_seconds": 60, "ttl_seconds": 600 })),
                call("w2", "budget_set", json!({ "space": "dev", "period": "day", "max_tokens": 10 })),
                usage,
                done,
            ]);
        }
        // Not a ticket task: the owner talks to the Veilleur.
        if !text.starts_with("You are working on ticket") && !text.starts_with("Your turn ended") {
            return Plan::Events(vec![Event::Delta { text: "Noted. ".into() }, call("g1", "goal_create", json!({ "text": text })), usage, done]);
        }
        let continuation = text.starts_with("Your turn ended");
        let ticket = word_after(text, "ticket ");
        let version = if continuation { number_after(text, "expected_version ") } else { number_after(text, "Its version is ") };
        let title = text.split("Title: ").nth(1).and_then(|rest| rest.lines().next()).unwrap_or("").to_string();
        if !continuation && title.contains("stubborn") {
            self.stubborn.lock().unwrap().insert(ticket.clone());
        }
        if title.contains("hang") {
            return Plan::Hang;
        }
        if title.contains("boom") {
            return Plan::Events(vec![Event::Error { code: ErrorCode::Unavailable, message: "the harness is down".into(), retryable: false }]);
        }
        if self.stubborn.lock().unwrap().contains(&ticket) {
            return Plan::Events(vec![Event::Delta { text: "Waiting for the tests to finish.".into() }, usage, done]);
        }
        if title.starts_with("Goal ") {
            // The Veilleur plans: one ticket per branch, then the plan is ready.
            return Plan::Events(vec![
                call("p1", "ticket_create", json!({ "space": "dev", "title": "Rake the leaves", "body": "In the garden.", "parent": ticket })),
                call("p2", "ticket_create", json!({ "space": "ops", "title": "Mow the lawn", "body": "Front and back.", "parent": ticket })),
                call("p3", "ticket_comment", json!({ "ticket": ticket, "text": "Plan: two tickets, one per branch." })),
                call("p4", "ticket_transition", json!({ "ticket": ticket, "state": "needs_review", "expected_version": version })),
                usage,
                done,
            ]);
        }
        Plan::Events(vec![
            Event::Delta { text: "On it. ".into() },
            call("c1", "ticket_comment", json!({ "ticket": ticket, "text": "Done by the script." })),
            call("c2", "ticket_transition", json!({ "ticket": ticket, "state": "done", "expected_version": version, "result": "Finished." })),
            usage,
            done,
        ])
    }
}

impl Provider for ScriptedProvider {
    fn name(&self) -> &str {
        "demo"
    }

    fn redactor(&self) -> Arc<dyn Redactor> {
        Arc::new(NoRedaction)
    }

    fn start_session(&self, _request: SessionRequest) -> BoxFuture<'_, Result<Box<dyn Session>, ProviderError>> {
        let shared = self.0.clone();
        Box::pin(async move { Ok(Box::new(ScriptedSession(shared)) as Box<dyn Session>) })
    }
}

struct ScriptedSession(Arc<Shared>);

impl Session for ScriptedSession {
    fn send(&self, message: UserMessage) -> BoxFuture<'_, Result<Turn, ProviderError>> {
        let shared = self.0.clone();
        Box::pin(async move {
            let (tx, rx) = mpsc::channel(64);
            match shared.plan(&message.text) {
                Plan::Events(events) => {
                    tokio::spawn(async move {
                        for event in events {
                            if tx.send(event).await.is_err() {
                                break;
                            }
                        }
                    });
                }
                Plan::Hang => {
                    // A harness that started a process and then says nothing, and ignores cancel.
                    let child = tokio::process::Command::new("sleep").arg("600").spawn().map_err(|e| ProviderError::Unavailable(e.to_string()))?;
                    if let Some(id) = child.id().and_then(procs::identify) {
                        shared.children.lock().unwrap().push(id);
                    }
                    tokio::spawn(async move {
                        let _held = (tx, child);
                        std::future::pending::<()>().await;
                    });
                }
            }
            Ok(Turn::new(rx, CancelToken::new()))
        })
    }

    fn cancel(&self) -> BoxFuture<'_, Result<(), ProviderError>> {
        Box::pin(async { Ok(()) })
    }

    fn usage(&self) -> UsageReport {
        UsageReport::default()
    }

    fn close(self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }
}

// ---- the rig -------------------------------------------------------------------------------

struct Rig {
    dir: tempfile::TempDir,
    app: arcula_server::App,
    session: String,
}

fn space(store: &mut Store, name: &str, parent: Option<&str>) {
    store.append(A, name, EventKind::SpaceCreated, "test", json!({})).unwrap();
    store.append(A, name, EventKind::SpaceLabeled, "test", json!({ "label": name, "parent": parent })).unwrap();
}

/// alice: assistants (the root, where the Veilleur lives) with dev, ops and lab below it. Every
/// folder has a bot bound to the provider `demo`.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    store.create_account(A, None).unwrap();
    store.set_setting("storage", "sqlite").unwrap();
    let session = store.create_session(A, 3600).unwrap();
    let app = arcula_server::app_at(store, false, path);
    let mut memory = app.memory(A).unwrap();
    space(&mut memory, "assistants", None);
    for name in ["dev", "ops", "lab"] {
        space(&mut memory, name, Some("assistants"));
    }
    for name in SPACES {
        assert!(memory.bot_ensure(A, name, 1).unwrap());
    }
    drop(memory);
    let rig = Rig { dir, app, session };
    let db = rig.db();
    for name in SPACES {
        db.execute("INSERT INTO bot_settings (account, space, provider, updated_at) VALUES (?1, ?2, 'demo', 1)", params![A, name]).unwrap();
    }
    rig
}

impl Rig {
    fn db(&self) -> Connection {
        Connection::open(self.dir.path().join("accounts").join(A).join("arcula.db")).unwrap()
    }

    fn store(&self) -> Store {
        self.app.memory(A).unwrap()
    }

    fn make(&self, space: &str, title: &str, priority: i64) -> String {
        let scope: Vec<String> = SPACES.iter().map(|s| s.to_string()).collect();
        let id = self.store().ticket_create(A, &scope, space, title, "", None, &Actor::Person(A.into()), arcula_core::now()).unwrap().id;
        self.db().execute("UPDATE cards SET priority = ?2 WHERE id = ?1", params![id, priority]).unwrap();
        id
    }

    fn ticket(&self, id: &str) -> Ticket {
        let scope: Vec<String> = SPACES.iter().map(|s| s.to_string()).collect();
        self.store().ticket_get(A, &scope, id, arcula_core::now()).unwrap().ticket
    }

    fn journal(&self) -> Vec<String> {
        self.store().autonomy_journal_tail(A, 200).unwrap().into_iter().map(|(_, kind, _, line)| format!("{kind}: {line}")).collect()
    }

    fn journal_has(&self, kind: &str) -> bool {
        self.journal().iter().any(|line| line.starts_with(&format!("{kind}: ")))
    }
}

fn config(rig: &Rig, tweak: impl FnOnce(&mut Config)) -> Config {
    let mut config = Config::standard(&rig.app);
    config.tick = Duration::from_millis(50);
    tweak(&mut config);
    config
}

fn supervisor(rig: &Rig, provider: Arc<ScriptedProvider>, config: Config) -> Arc<Supervisor> {
    let hub = Arc::new(ChatHub::with_provider(provider).with_general("assistants"));
    Supervisor::new(rig.app.clone(), hub, config, Arc::new(SystemClock))
}

async fn wait_for(what: &str, seconds: u64, mut condition: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !condition() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn kill_processes(ids: &[ProcessId]) {
    for id in ids {
        let _ = std::process::Command::new("kill").arg("-9").arg(id.pid.to_string()).status();
    }
}

// ---- the queue drains unattended, and a restart loses nothing -------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queue_of_five_tickets_drains_unattended_and_survives_a_restart() {
    let rig = rig();
    // The real demo provider plays the bots: its fixtures do a ticket by tool calls.
    let hub = || Arc::new(ChatHub::demo().with_general("assistants"));
    let scope: Vec<String> = SPACES.iter().map(|s| s.to_string()).collect();
    let first_two = [rig.make("dev", "ticket 5", 5), rig.make("dev", "ticket 4", 4)];

    // First life: two tickets are taken in priority order, nobody asking. The folder cap is one.
    let first = Supervisor::new(rig.app.clone(), hub(), config(&rig, |_| {}), Arc::new(SystemClock));
    let loop_task = tokio::spawn(first.clone().run_loop());
    wait_for("the first two tickets", 20, || first_two.iter().all(|id| rig.ticket(id).state == TicketState::Done)).await;
    // The process dies: the loop stops, and what a dead process leaves is left in the database.
    // `abort` does not stop a pass that is under way: wait for the loop to be gone, or it can take
    // one of the tickets made below, and the second life then treats that live run as orphaned.
    loop_task.abort();
    let _ = loop_task.await;
    assert!(first.wait_idle(Duration::from_secs(10)).await, "the runs of the first life end");

    let rest = [rig.make("dev", "ticket 3", 3), rig.make("dev", "ticket 2", 2), rig.make("dev", "ticket 1", 1)];
    let store = rig.store();
    let victim = &rest[0];
    // A run that was in the middle of ticket 3 when the process died: the claim, the record of the
    // run owned by a process that no longer exists, and the run of the bot left `running`.
    let mut ghost = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    let ghost_id = procs::identify(ghost.id()).unwrap();
    ghost.kill().unwrap();
    ghost.wait().unwrap();
    assert_eq!(procs::state_of(&ghost_id), ProcessState::Dead);
    store.ticket_claim(A, &scope, victim, &Actor::Bot("dev".into()), None, arcula_core::now()).unwrap();
    let ghost_run = store
        .autonomy_run_start(
            A,
            &arcula_core::bots::autonomy::queue::NewRun {
                space: "dev",
                card_id: victim,
                harness: "demo",
                credential: "",
                holder: "bot:dev",
                owner: Some((ghost_id.pid, ghost_id.start_ticks)),
            },
            arcula_core::now(),
        )
        .unwrap();
    let bot_run = store.bot_run_start(A, "dev", None, "demo", None, arcula_core::now()).unwrap();
    // And a trigger that came due while the process was down.
    store
        .autonomy_trigger_add(
            A,
            &arcula_core::bots::autonomy::schedule::NewTrigger {
                name: "hourly",
                kind: "interval",
                spec: "1h",
                action: "pass",
                space: None,
                payload: json!({}),
                run_once_when_missed: true,
            },
            arcula_core::now() - 5 * 3600,
        )
        .unwrap();
    drop(store);

    // Second life: a fresh supervisor with a fresh chat hub, as after a restart.
    let second = Supervisor::new(rig.app.clone(), hub(), config(&rig, |_| {}), Arc::new(SystemClock));
    let loop_task = tokio::spawn(second.clone().run_loop());
    wait_for("the other tickets", 30, || rest.iter().all(|id| rig.ticket(id).state == TicketState::Done)).await;
    wait_for("the runs to settle", 10, || second.live_count() == 0).await;
    loop_task.abort();

    let store = rig.store();
    let orphan = store.autonomy_run(A, ghost_run).unwrap().unwrap();
    assert_eq!((orphan.state.as_str(), orphan.outcome.as_str()), ("orphaned", "orphaned"));
    assert_eq!(store.bot_run_state(A, bot_run).unwrap().as_deref(), Some("failed"), "the run of the dead process is closed");
    assert_eq!(store.autonomy_ticket(victim).unwrap().strikes, 0, "a dead process is not the ticket's fault");
    let journal = rig.journal();
    assert!(journal.iter().any(|l| l.contains("orphaned")), "{journal:?}");
    assert!(journal.iter().any(|l| l.starts_with("catch_up")), "the overdue trigger caught up once: {journal:?}");
    // Every ticket ended by a state change and a short result comment of the bot, on its own.
    for id in first_two.iter().chain(rest.iter()) {
        let ticket = rig.ticket(id);
        assert_eq!(ticket.result.as_deref(), Some("Finished by the demo provider."), "{id}");
        assert!(ticket.comments.iter().any(|c| c.author == "bot:dev" && c.text == "Done by the demo provider."), "{id}");
    }
    let finished: Vec<_> = store.autonomy_recent_runs(A, 50).unwrap().into_iter().filter(|r| r.outcome == "transitioned").collect();
    assert_eq!(finished.len(), 5);
    // Higher priority went first.
    let order: Vec<&str> = finished.iter().rev().map(|r| r.card_id.as_str()).collect();
    assert_eq!(order[..2], [first_two[0].as_str(), first_two[1].as_str()]);
    // The ledger counted every run: 150 tokens each.
    let usage = store.autonomy_usage(A, "global", "", Period::Day, arcula_core::now()).unwrap();
    assert_eq!(usage.tokens, 5 * 150);
    let status = store.autonomy_status(A, arcula_core::now(), 900).unwrap();
    assert_eq!(status["queue_depth"], 0);
    assert!(status["last_tick_at"].is_i64());
}

// ---- a hung provider --------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hung_providers_are_found_stopped_and_their_processes_killed() {
    let rig = rig();
    let (provider, shared) = scripted((10, 10));
    let hung: Vec<String> = ["dev", "ops", "lab"].iter().map(|space| rig.make(space, &format!("hang in {space}"), 0)).collect();
    let sup = supervisor(
        &rig,
        provider,
        config(&rig, |c| {
            c.policy.no_event_secs = 2;
            c.policy.run_timeout_secs = 600;
            c.cancel_grace_secs = 1;
        }),
    );
    rig.store().autonomy_set_global_cap(A, 3, arcula_core::now()).unwrap();
    // The harness adapter tells the supervisor about the processes it starts.
    let board = sup.clone();
    let reporter = {
        let shared = shared.clone();
        tokio::spawn(async move {
            let mut known = 0;
            loop {
                let list: Vec<ProcessId> = shared.children.lock().unwrap().clone();
                for id in list.iter().skip(known) {
                    board.children().report("demo", *id);
                }
                known = list.len();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
    };
    let loop_task = tokio::spawn(sup.clone().run_loop());
    wait_for("three runs to start", 10, || sup.live_count() == 3).await;
    // Nothing is going to answer: the watchdog finds the silence, asks, waits, then drops the task.
    wait_for("the hung runs to be stopped", 25, || sup.live_count() == 0).await;
    loop_task.abort();
    reporter.abort();

    let children: Vec<ProcessId> = shared.children.lock().unwrap().clone();
    let store = rig.store();
    for id in &hung {
        let ticket = rig.ticket(id);
        assert_eq!(ticket.state, TicketState::Open, "the ticket is released");
        assert!(ticket.holder.is_none());
        let state = store.autonomy_ticket(id).unwrap();
        assert_eq!(state.strikes, 1);
        assert!(state.not_before.is_some(), "a back-off applies");
    }
    let runs = store.autonomy_recent_runs(A, 10).unwrap();
    assert_eq!(runs.iter().filter(|r| r.outcome == "no_event").count(), 3, "{runs:?}");
    assert!(rig.journal_has("no_event"));
    assert!(rig.journal_has("abort"), "the task that ignored cancel was dropped");
    // The harness is held back after the failures, so nothing restarts at once.
    let pace = store.autonomy_pace(A, "demo", "", arcula_core::now(), &[], None, true).unwrap();
    assert!(pace.is_stop(), "{pace:?}");
    // The processes of the hung harness are gone.
    wait_for("the child processes to be stopped", 10, || children.iter().all(|id| procs::state_of(id) != ProcessState::Alive)).await;
    kill_processes(&children);
    assert_eq!(children.len(), 3);
}

// ---- the kill switch and the pause -------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_kill_switch_stops_every_run_and_survives_until_resume() {
    let rig = rig();
    let (provider, shared) = scripted((10, 10));
    let stuck = rig.make("dev", "hang forever", 0);
    let sup = supervisor(&rig, provider, config(&rig, |c| c.cancel_grace_secs = 1));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    wait_for("the run to start", 10, || sup.live_count() == 1).await;
    rig.store().autonomy_set_killed(A, true, "owner", arcula_core::now()).unwrap();
    wait_for("the run to be stopped", 15, || sup.live_count() == 0).await;
    let ticket = rig.ticket(&stuck);
    assert_eq!(ticket.state, TicketState::Open, "the ticket is given back");
    assert_eq!(rig.store().autonomy_ticket(&stuck).unwrap().strikes, 0, "a switch is not the ticket's fault");
    let status = rig.store().autonomy_status(A, arcula_core::now(), 900).unwrap();
    assert_eq!(status["state"], "killed");
    // Nothing starts while it is set, even with work waiting.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(sup.live_count(), 0);
    assert!(rig.journal_has("control"));
    // Resuming lifts it, and work starts again.
    rig.store().autonomy_set_paused(A, false, "owner", arcula_core::now()).unwrap();
    wait_for("work to start again", 10, || sup.live_count() == 1).await;
    // The file at the shell does the same without the database.
    let file = rig.dir.path().join("autonomy.kill");
    std::fs::write(&file, b"").unwrap();
    wait_for("the file to stop the run", 15, || sup.live_count() == 0).await;
    assert_eq!(rig.store().autonomy_status(A, arcula_core::now(), 900).unwrap()["state"], "running");
    loop_task.abort();
    kill_processes(&shared.children.lock().unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_holds_new_runs_and_run_once_does_one_pass() {
    let rig = rig();
    let (provider, _) = scripted((10, 10));
    let id = rig.make("dev", "plain", 0);
    let sup = supervisor(&rig, provider, config(&rig, |_| {}));
    rig.store().autonomy_set_paused(A, true, "owner", arcula_core::now()).unwrap();
    let loop_task = tokio::spawn(sup.clone().run_loop());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rig.ticket(&id).state, TicketState::Open, "paused: nothing starts");
    assert_eq!(rig.store().autonomy_status(A, arcula_core::now(), 900).unwrap()["state"], "paused");
    rig.store().autonomy_request_run_once(A, arcula_core::now()).unwrap();
    wait_for("the one pass", 10, || rig.ticket(&id).state == TicketState::Done).await;
    loop_task.abort();
}

// ---- finish then take the next one; loops are escalated ----------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_that_never_moves_is_given_back_struck_and_finally_escalated() {
    let rig = rig();
    let (provider, _) = scripted((10, 10));
    let stubborn = rig.make("dev", "stubborn ticket", 5);
    let other = rig.make("dev", "plain ticket", 1);
    let sup = supervisor(&rig, provider, config(&rig, |_| {}));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    for strike in 1..=3 {
        let id = stubborn.clone();
        wait_for("a strike", 20, || rig.store().autonomy_ticket(&id).unwrap().strikes >= strike || rig.ticket(&id).state == TicketState::NeedsYou).await;
        // The back-off keeps it from being retried at once; the test skips the wait.
        rig.store()
            .autonomy_ticket_set(A, &stubborn, &arcula_core::bots::autonomy::queue::TicketFlags { not_before: Some(None), ..Default::default() }, arcula_core::now())
            .unwrap();
    }
    wait_for("the escalation", 20, || rig.ticket(&stubborn).state == TicketState::NeedsYou).await;
    wait_for("the other ticket", 10, || rig.ticket(&other).state == TicketState::Done).await;
    loop_task.abort();
    let ticket = rig.ticket(&stubborn);
    assert!(ticket.question.as_deref().unwrap_or("").contains("Autonomous work stopped"));
    // The parent folder got a ticket about it, and the strikes were reset.
    let scope: Vec<String> = SPACES.iter().map(|s| s.to_string()).collect();
    let in_parent = rig.store().tickets_in(A, &scope, Some("assistants"), false, 50, arcula_core::now()).unwrap();
    assert!(in_parent.iter().any(|t| t.title.starts_with("Escalated from dev: stubborn ticket")), "{in_parent:?}");
    assert!(rig.journal_has("escalate"));
    assert!(rig.ticket(&stubborn).comments.iter().any(|c| c.text.contains("ended without moving the ticket")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failing_harness_is_held_back_and_the_ticket_is_released() {
    let rig = rig();
    let (provider, _) = scripted((10, 10));
    let id = rig.make("dev", "boom", 0);
    let sup = supervisor(&rig, provider, config(&rig, |_| {}));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    wait_for("the failure", 10, || rig.store().autonomy_ticket(&id).unwrap().strikes == 1).await;
    loop_task.abort();
    assert_eq!(rig.ticket(&id).state, TicketState::Open);
    let state = rig.store().autonomy_harness_state(A, "demo").unwrap().unwrap();
    assert_eq!(state.0, 1);
    assert!(state.1.unwrap() > arcula_core::now());
}

// ---- pacing ------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cap_stops_new_runs_until_it_is_raised() {
    let rig = rig();
    let (provider, _) = scripted((100, 50));
    let first = rig.make("dev", "first", 2);
    let second = rig.make("dev", "second", 1);
    // One run uses 150 tokens: the day allows exactly one.
    rig.store().autonomy_limit_set(A, "global", "", Period::Day, Some(150), None, 80).unwrap();
    let sup = supervisor(&rig, provider, config(&rig, |_| {}));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    wait_for("the first ticket", 10, || rig.ticket(&first).state == TicketState::Done).await;
    wait_for("the stop to be noted", 10, || rig.journal_has("pacing")).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(rig.ticket(&second).state, TicketState::Open, "the cap holds");
    let status = rig.store().autonomy_status(A, arcula_core::now(), 900).unwrap();
    assert_eq!(status["pacing"][0]["pace"], "stop");
    assert_eq!(status["queue_depth"], 1);
    assert_eq!(status["spend_today"]["by_harness"]["demo"]["day"]["input_tokens"], 100);
    // Raised, it goes on.
    rig.store().autonomy_limit_set(A, "global", "", Period::Day, Some(10_000), None, 80).unwrap();
    wait_for("the second ticket", 10, || rig.ticket(&second).state == TicketState::Done).await;
    loop_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn later_and_on_hold_tickets_are_never_taken() {
    let rig = rig();
    let (provider, _) = scripted((10, 10));
    let later = rig.make("dev", "later one", 9);
    let held = rig.make("dev", "held one", 9);
    let plain = rig.make("dev", "plain one", 0);
    let store = rig.store();
    store
        .autonomy_ticket_set(A, &later, &arcula_core::bots::autonomy::queue::TicketFlags { milestone: Some(Some("Later".into())), ..Default::default() }, arcula_core::now())
        .unwrap();
    store
        .autonomy_ticket_set(A, &held, &arcula_core::bots::autonomy::queue::TicketFlags { on_hold: Some(true), ..Default::default() }, arcula_core::now())
        .unwrap();
    // A folder with autonomy off is left alone too.
    let off = rig.make("ops", "in a paused folder", 0);
    store.autonomy_folder_set(A, "ops", false, 1).unwrap();
    drop(store);
    let sup = supervisor(&rig, provider, config(&rig, |_| {}));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    wait_for("the plain ticket", 10, || rig.ticket(&plain).state == TicketState::Done).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    loop_task.abort();
    for id in [&later, &held, &off] {
        assert_eq!(rig.ticket(id).state, TicketState::Open);
    }
    let blocked = rig.store().autonomy_status(A, arcula_core::now(), 900).unwrap()["blocked"].clone();
    assert_eq!((blocked["later"].clone(), blocked["on_hold"].clone()), (json!(1), json!(1)));
}

// ---- the Veilleur ------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_veilleur_turns_a_sentence_into_a_goal_and_the_branches_do_the_work() {
    let rig = rig();
    let (provider, _) = scripted((10, 10));
    let hub = Arc::new(ChatHub::with_provider(provider.clone()).with_general("assistants"));
    // The owner talks to the bot of the top folder, in a plain sentence.
    let channel = hub.channel(A, "assistants");
    let cancel = channel.begin_turn().unwrap();
    let mut engine = Engine::new(hub.clone(), rig.app.clone(), channel.clone(), A, cancel).ok().unwrap();
    // `task` hands the sentence to the provider as it is; a real harness gets chat text the same way.
    engine.task("assistants", "Keep the garden tidy this week").await;
    channel.end_turn();
    let goals = rig.store().autonomy_goals(A, true).unwrap();
    assert_eq!(goals.len(), 1, "the sentence became a goal");
    assert_eq!(goals[0].text, "Keep the garden tidy this week");
    assert_eq!(goals[0].status, "planning");
    // The goal tools exist for the Veilleur only: the bot of another folder is refused.
    let channel = hub.channel(A, "dev");
    let cancel = channel.begin_turn().unwrap();
    let mut engine = Engine::new(hub.clone(), rig.app.clone(), channel.clone(), A, cancel).ok().unwrap();
    engine.task("dev", "Please also do the roof").await;
    channel.end_turn();
    assert_eq!(rig.store().autonomy_goals(A, true).unwrap().len(), 1);

    // The worker loop plans it, then the branches do the tickets, and the goal ends done.
    let sup = Supervisor::new(rig.app.clone(), hub, config(&rig, |_| {}), Arc::new(SystemClock));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    let goal = goals[0].id;
    wait_for("the goal to be done", 30, || rig.store().autonomy_goal(A, goal).unwrap().unwrap().status == "done").await;
    loop_task.abort();
    let store = rig.store();
    let goal = store.autonomy_goal(A, goal).unwrap().unwrap();
    let progress = store.autonomy_goal_progress(A, &goal).unwrap();
    assert_eq!((progress.total, progress.done, progress.percent), (2, 2, 100));
    assert_eq!(rig.ticket(goal.plan_card.as_ref().unwrap()).state, TicketState::Done);
}

// ---- the routes --------------------------------------------------------------------------------

struct Reply {
    status: u16,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not json: {}", self.body))
    }
}

async fn as_person(app: &axum::Router, session: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
    let mut request = Request::builder()
        .method(Method::from_bytes(method.as_bytes()).unwrap())
        .uri(path)
        .header("host", "scribe.test")
        .header("cookie", format!("arcula_session={session}; arcula_csrf=csrf-value"))
        .header("origin", "https://scribe.test")
        .header("x-csrf-token", "csrf-value")
        .header("content-type", "application/json");
    let body = match body {
        Some(value) => Body::from(value.to_string()),
        None => Body::empty(),
    };
    request = request.header("accept", "application/json");
    let response = app.clone().oneshot(request.body(body).unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply { status, body: String::from_utf8_lossy(&bytes).to_string() }
}

#[tokio::test]
async fn the_routes_serve_the_status_the_goals_and_the_switches() {
    let rig = rig();
    let router = arcula_server::router_with_bots(rig.app.clone(), Runtime::session()).layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))));
    let s = rig.session.as_str();
    let base = "/api/bots/v1/autonomy";

    // No credential, no answer.
    let anonymous = router.clone().oneshot(Request::builder().uri(format!("{base}/status")).header("host", "scribe.test").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(anonymous.status().as_u16(), 401);

    let status = as_person(&router, s, "GET", &format!("{base}/status"), None).await;
    assert_eq!(status.status, 200, "{}", status.body);
    let status = status.json();
    for key in ["state", "queue_depth", "running", "stuck_count", "last_tick_at", "next_wakeups", "spend_today", "pacing", "goals", "dispatcher", "journal"] {
        assert!(status.get(key).is_some(), "missing {key}");
    }
    assert_eq!(status["dispatcher"], json!({ "space": "assistants", "harness_bound": true }));

    // Goals: create, list, change, cancel.
    let made = as_person(&router, s, "POST", &format!("{base}/goals"), Some(json!({ "text": "Prepare the papers", "folders": ["dev"], "priority": 3, "budget_cap": { "amount": 5, "currency": "EUR" } }))).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let goal = made.json()["goal"].clone();
    assert_eq!((goal["status"].clone(), goal["priority"].clone(), goal["budget_cap"]["amount"].clone()), (json!("planning"), json!(3), json!(5.0)));
    assert!(goal["plan_ticket"]["id"].is_string());
    let id = goal["id"].as_i64().unwrap();
    let bad = as_person(&router, s, "POST", &format!("{base}/goals"), Some(json!({ "text": "  " }))).await;
    assert_eq!(bad.status, 400);
    let list = as_person(&router, s, "GET", &format!("{base}/goals"), None).await.json();
    assert_eq!(list["goals"].as_array().unwrap().len(), 1);
    let patched = as_person(&router, s, "PATCH", &format!("{base}/goals/{id}"), Some(json!({ "status": "paused", "budget_cap": null, "priority": 7 }))).await;
    assert_eq!(patched.status, 200, "{}", patched.body);
    assert_eq!((patched.json()["goal"]["status"].clone(), patched.json()["goal"]["budget_cap"].clone()), (json!("paused"), Value::Null));
    let cancelled = as_person(&router, s, "POST", &format!("{base}/goals/{id}/cancel"), None).await;
    assert_eq!(cancelled.json()["goal"]["status"], "cancelled");
    assert_eq!(as_person(&router, s, "GET", &format!("{base}/goals/999"), None).await.status, 404);
    assert_eq!(as_person(&router, s, "GET", &format!("{base}/goals"), None).await.json()["goals"].as_array().unwrap().len(), 0);
    assert_eq!(as_person(&router, s, "GET", &format!("{base}/goals?status=all"), None).await.json()["goals"].as_array().unwrap().len(), 1);

    // Folders, tickets, pacing, triggers, webhook.
    let paused = as_person(&router, s, "PUT", &format!("{base}/folders/dev"), Some(json!({ "enabled": false }))).await;
    assert_eq!(paused.json(), json!({ "space": "dev", "enabled": false, "max_concurrent": 1 }));
    assert_eq!(as_person(&router, s, "PUT", &format!("{base}/folders/nowhere"), Some(json!({ "enabled": false }))).await.status, 404);
    let folders = as_person(&router, s, "GET", &format!("{base}/folders"), None).await.json();
    assert!(folders["folders"].as_array().unwrap().iter().any(|f| f["space"] == "dev" && f["enabled"] == false));
    let ticket = rig.make("ops", "marked", 0);
    let marked = as_person(&router, s, "PUT", &format!("{base}/tickets/{ticket}"), Some(json!({ "milestone": "later", "on_hold": true }))).await;
    assert_eq!((marked.json()["milestone"].clone(), marked.json()["on_hold"].clone()), (json!("later"), json!(true)));
    let limit = as_person(&router, s, "PUT", &format!("{base}/limits"), Some(json!({ "scope": "harness", "key": "demo", "period": "week", "max_tokens": 1000 }))).await;
    assert_eq!(limit.status, 200, "{}", limit.body);
    let rate = as_person(&router, s, "PUT", &format!("{base}/rates"), Some(json!({ "harness": "demo", "input_per_mtok": 3, "output_per_mtok": 15 }))).await;
    assert_eq!(rate.status, 200, "{}", rate.body);
    let pacing = as_person(&router, s, "GET", &format!("{base}/pacing"), None).await.json();
    assert_eq!(pacing["limits"][0]["limit"]["max_tokens"], 1000);
    assert_eq!(pacing["rates"][0]["output_per_mtok"], 15.0);
    let added = as_person(&router, s, "POST", &format!("{base}/triggers"), Some(json!({ "name": "morning", "kind": "cron", "spec": "0 9 * * *" }))).await;
    assert_eq!(added.status, 201, "{}", added.body);
    assert_eq!(as_person(&router, s, "POST", &format!("{base}/triggers"), Some(json!({ "name": "bad", "kind": "cron", "spec": "nope" }))).await.status, 400);
    let hook = as_person(&router, s, "POST", &format!("{base}/webhook/deploy"), Some(json!({ "ref": "main" }))).await;
    assert_eq!(hook.status, 202);
    assert_eq!(as_person(&router, s, "DELETE", &format!("{base}/triggers/morning"), None).await.status, 200);

    // The switches, owner level.
    for (action, state) in [("pause", "paused"), ("resume", "running"), ("kill", "killed"), ("resume", "running")] {
        let reply = as_person(&router, s, "POST", &format!("{base}/control"), Some(json!({ "action": action }))).await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(reply.json()["state"], state, "{action}");
    }
    assert_eq!(as_person(&router, s, "POST", &format!("{base}/control"), Some(json!({ "action": "explode" }))).await.status, 400);
}

// ---- modes, workers and budgets ----------------------------------------------------------------

fn tree_of_rig() -> arcula_core::bots::autonomy::budgets::Tree {
    ["assistants", "dev", "ops", "lab"].iter().map(|s| (s.to_string(), if *s == "assistants" { None } else { Some("assistants".to_string()) })).chain([("island".to_string(), None)]).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_mode_comes_from_the_tree_and_a_plan_bot_is_refused_what_executes() {
    use arcula_core::bots::autonomy::modes::Mode;
    let rig = rig();
    let (provider, _) = scripted((10, 10));
    // Defaults: the root is a planner, a leaf does both. Nothing is inherited.
    let store = rig.store();
    let rows = store.autonomy_modes_refresh(A, &tree_of_rig()).unwrap();
    let mode = |space: &str| rows.iter().find(|r| r.space == space).map(|r| (r.mode, r.source.clone())).unwrap();
    assert_eq!(mode("assistants"), (Mode::Plan, "default: root folder".to_string()));
    assert_eq!(mode("dev"), (Mode::Hybrid, "default: leaf folder".to_string()));
    drop(store);

    // The queue never hands an execution ticket to a plan bot, and gives it its plan tickets.
    let hub = Arc::new(ChatHub::with_provider(provider.clone()).with_general("assistants"));
    let sup = Supervisor::new(rig.app.clone(), hub.clone(), config(&rig, |_| {}), Arc::new(SystemClock));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    // The first pass only sets the cursors; a ticket created after it is news.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let exec_ticket = rig.make("assistants", "an execution ticket in a planner's folder", 5);
    wait_for("a planning pass to be done", 15, || {
        let scope: Vec<String> = SPACES.iter().map(|s| s.to_string()).collect();
        rig.store().tickets_in(A, &scope, Some("assistants"), true, 50, arcula_core::now()).unwrap().iter().any(|t| t.title == "Planning pass" && t.state == TicketState::Done)
    })
    .await;
    loop_task.abort();
    assert!(sup.wait_idle(Duration::from_secs(10)).await);
    assert_eq!(rig.ticket(&exec_ticket).state, TicketState::Open, "a plan bot never takes an execution ticket");

    // The server refuses the claim of a plan bot, whatever the provider emits.
    let run = |space: &'static str, text: String, worker: bool| {
        let hub = hub.clone();
        let app = rig.app.clone();
        async move {
            let channel = hub.channel(A, space);
            let cancel = channel.begin_turn().unwrap();
            let engine = Engine::new(hub.clone(), app, channel.clone(), A, cancel).ok().unwrap();
            let mut engine = if worker { engine.with_worker(1, json!({})) } else { engine };
            engine.task(space, &text).await;
            channel.end_turn();
        }
    };
    run("assistants", format!("claim {exec_ticket}"), false).await;
    assert_eq!(rig.ticket(&exec_ticket).state, TicketState::Open);
    let audit = rig.store().bot_audit_rows(A, "assistants", 50).unwrap();
    assert!(audit.iter().any(|(kind, _, detail)| kind == "ticket_tool_refused" && detail.contains("mode")), "{audit:?}");
    // An exec-capable bot may claim it (the leaf folder's own ticket).
    let leaf_ticket = rig.make("dev", "ordinary", 0);
    run("dev", format!("claim {leaf_ticket}"), false).await;
    assert_eq!(rig.ticket(&leaf_ticket).state, TicketState::InProgress);
    // A bot that is not a manager has no worker or budget tools; a worker has no ticket tools.
    run("dev", "spawn".into(), false).await;
    let audit = rig.store().bot_audit_rows(A, "dev", 50).unwrap();
    assert!(audit.iter().filter(|(kind, _, _)| kind == "manager_tool_refused").count() >= 2, "{audit:?}");
    assert!(rig.store().autonomy_workers(A, true).unwrap().is_empty());
    let other = rig.make("ops", "for a worker to refuse", 0);
    run("ops", format!("claim {other}"), true).await;
    assert_eq!(rig.ticket(&other).state, TicketState::Open, "a disposable worker does not touch tickets");

    // An explicit mode overrides the default and is not inherited.
    let rows = rig.store().autonomy_mode_set(A, "dev", Some(Mode::Plan), &tree_of_rig()).unwrap();
    let row = |space: &str| rows.iter().find(|r| r.space == space).unwrap().clone();
    assert_eq!((row("dev").mode, row("dev").source.as_str()), (Mode::Plan, "explicit"));
    assert_eq!(row("ops").mode, Mode::Hybrid);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_manager_spawns_three_workers_one_overspends_and_everything_is_cleaned_up() {
    use arcula_core::bots::autonomy::modes::Mode;
    use arcula_core::bots::autonomy::workers::{SpawnRequest, WorkerLimits};
    let rig = rig();
    let tree = tree_of_rig();
    let origin = rig.make("assistants", "Review the three components", 0);
    let spawn = |space: &str, task: &str, tweak: &dyn Fn(&mut SpawnRequest)| {
        let mut request = SpawnRequest {
            creator: "assistants".into(),
            creator_worker: None,
            space: space.into(),
            ticket: Some(origin.clone()),
            task: task.into(),
            max_tokens: Some(400),
            max_cost_micro: None,
            wall_secs: 60,
            ttl_secs: 300,
            tools: None,
            harness: None,
            model: None,
            roles: Vec::new(),
        };
        tweak(&mut request);
        let mode = if request.creator == "dev" { Mode::Exec } else { Mode::Plan };
        arcula_server::bots::autonomy::tools::spawn(&rig.store(), A, &request, Some(mode), &tree, WorkerLimits::default(), arcula_core::now())
    };
    let none = |_: &mut SpawnRequest| {};
    let ids: Vec<i64> = [("dev", "check the build log"), ("ops", "check the deploy"), ("lab", "overspend on purpose")]
        .iter()
        .map(|(space, task)| spawn(space, task, &none).unwrap().id)
        .collect();
    // The rules of the server, whoever asks.
    let refusal = |result: Result<arcula_core::bots::autonomy::workers::Worker, arcula_core::Error>| result.unwrap_err().to_string();
    assert!(refusal(spawn("dev", "a fourth", &none)).contains("already has 3 live workers"));
    assert!(refusal(spawn("island", "wider perimeter", &none)).contains("outside the perimeter"));
    assert!(refusal(spawn("dev", "wider tools", &|r| r.tools = Some(vec!["Bash".into()]))).contains("not among the grants"));
    assert!(refusal(spawn("dev", "no budget", &|r| r.max_tokens = None)).contains("needs a budget"));
    assert!(refusal(spawn("dev", "nested", &|r| r.creator_worker = Some(ids[0]))).contains("does not create workers"));
    assert!(refusal(spawn("dev", "by an exec bot", &|r| r.creator = "dev".into())).contains("only a manager"));

    let sup = Supervisor::new(rig.app.clone(), Arc::new(ChatHub::demo().with_general("assistants")), config(&rig, |_| {}), Arc::new(SystemClock));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    wait_for("the workers to be disposed", 30, || rig.store().autonomy_workers(A, true).unwrap().iter().all(|w| w.state == "disposed")).await;
    loop_task.abort();
    let store = rig.store();
    let workers = store.autonomy_workers(A, true).unwrap();
    let by = |id: i64| workers.iter().find(|w| w.id == id).unwrap().clone();
    for id in &ids[..2] {
        let w = by(*id);
        assert_eq!(w.outcome, "done", "{w:?}");
        assert!(w.result.starts_with("Report: I looked"), "{}", w.result);
        assert_eq!(w.input_tokens + w.output_tokens, 150);
    }
    let over = by(ids[2]);
    assert_eq!(over.outcome, "budget", "{over:?}");
    assert!(over.input_tokens + over.output_tokens >= 600);
    // The results arrived as comments on the ticket of the manager, under the identity of each worker.
    let comments = rig.ticket(&origin).comments;
    for id in &ids {
        assert!(comments.iter().any(|c| c.author == format!("bot:worker-{id}") && c.text.contains(&format!("Worker {id} report"))), "{comments:?}");
    }
    // Scratch workspaces are gone; the result stays in the database and the journal says so.
    for id in &ids {
        let dir = rig.dir.path().join("autonomy").join("workers").join(id.to_string());
        assert!(!dir.exists(), "{}", dir.display());
    }
    let journal = rig.journal();
    assert!(journal.iter().any(|l| l.contains("disposed: workspace deleted, result kept")), "{journal:?}");
    // The spending counts in the pool of the manager and in the global pacing.
    let used = store.autonomy_subtree_usage(A, &tree, "assistants", Period::Day, arcula_core::now(), &[]).unwrap();
    assert!(used.tokens >= 150 + 150 + 600, "{used:?}");
    assert_eq!(store.autonomy_run(A, 1).unwrap().is_some(), true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hard_stop_halts_the_right_subtree_only_and_allocations_obey_the_pool_above() {
    use arcula_core::bots::autonomy::budgets::Author;
    let rig = rig();
    let tree = tree_of_rig();
    let d1 = rig.make("dev", "dev one", 2);
    let d2 = rig.make("dev", "dev two", 1);
    let o1 = rig.make("ops", "ops one", 2);
    let o2 = rig.make("ops", "ops two", 1);
    // dev holds 100 tokens for the day: one run (150 tokens) is over it. ops has no pool.
    rig.store().autonomy_budget_set(A, &tree, &Author::Owner(A.into()), "dev", Period::Day, Some(100), None, 80, arcula_core::now()).unwrap();
    let sup = Supervisor::new(rig.app.clone(), Arc::new(ChatHub::demo().with_general("assistants")), config(&rig, |_| {}), Arc::new(SystemClock));
    let loop_task = tokio::spawn(sup.clone().run_loop());
    wait_for("ops to finish and dev to do one", 20, || [&d1, &o1, &o2].iter().all(|id| rig.ticket(id).state == TicketState::Done)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rig.ticket(&d2).state, TicketState::Open, "the dev subtree is stopped at its cap");
    let tree_view = rig.store().autonomy_budget_tree(A, &tree, None, arcula_core::now()).unwrap();
    let dev = tree_view["budgets"][0]["children"].as_array().unwrap().iter().find(|c| c["space"] == "dev").unwrap().clone();
    assert!(dev["pools"]["day"]["spent_tokens"].as_u64().unwrap() >= 150);
    assert_eq!(dev["pools"]["day"]["remaining_tokens"], 0);
    // Raised by the owner, it goes on.
    rig.store().autonomy_budget_set(A, &tree, &Author::Owner(A.into()), "dev", Period::Day, Some(10_000), None, 80, arcula_core::now()).unwrap();
    wait_for("dev two", 10, || rig.ticket(&d2).state == TicketState::Done).await;
    loop_task.abort();

    // A child never gets more than the manager holds: over the routes too.
    let router = arcula_server::router_with_bots(rig.app.clone(), Runtime::session()).layer(axum::Extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242)))));
    let s = rig.session.as_str();
    let base = "/api/bots/v1/autonomy/budgets";
    async fn put_budget(router: &axum::Router, session: &str, space: &str, tokens: u64) -> Reply {
        as_person(router, session, "PUT", &format!("/api/bots/v1/autonomy/budgets/{space}"), Some(json!({ "period": "day", "max_tokens": tokens }))).await
    }
    // `assistants` has no pool yet, so nothing limits dev: give the root 5000 and lower dev's to fit.
    assert_eq!(put_budget(&router, s, "dev", 3_000).await.status, 200);
    assert_eq!(put_budget(&router, s, "assistants", 5_000).await.status, 200);
    assert_eq!(put_budget(&router, s, "dev", 6_000).await.status, 400, "above what the parent holds");
    assert_eq!(put_budget(&router, s, "ops", 2_500).await.status, 400, "the allocations would add up to more than the pool");
    assert_eq!(put_budget(&router, s, "ops", 2_000).await.status, 200);
    let view = as_person(&router, s, "GET", base, None).await.json();
    assert_eq!(view["budgets"][0]["pools"]["day"]["allocated_tokens"], 5_000);
    let modes = as_person(&router, s, "GET", "/api/bots/v1/autonomy/modes", None).await.json();
    assert!(modes["modes"].as_array().unwrap().iter().any(|m| m["space"] == "assistants" && m["mode"] == "plan" && m["source"] == "default: root folder"));
    let put = as_person(&router, s, "PUT", "/api/bots/v1/autonomy/modes/dev", Some(json!({ "mode": "exec" }))).await;
    assert_eq!((put.json()["mode"].clone(), put.json()["source"].clone()), (json!("exec"), json!("explicit")));
    assert_eq!(as_person(&router, s, "PUT", "/api/bots/v1/autonomy/modes/dev", Some(json!({ "mode": "boss" }))).await.status, 400);
    // Workers over the routes: the owner asks; a rule broken answers 403 with the reason.
    let made = as_person(&router, s, "POST", "/api/bots/v1/autonomy/workers", Some(json!({ "space": "dev", "task": "look", "max_tokens": 100, "wall_seconds": 60, "ttl_seconds": 300 }))).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let refused = as_person(&router, s, "POST", "/api/bots/v1/autonomy/workers", Some(json!({ "space": "dev", "task": "look", "wall_seconds": 60, "ttl_seconds": 300 }))).await;
    assert_eq!(refused.status, 403);
    let id = made.json()["worker"]["id"].as_i64().unwrap();
    assert_eq!(as_person(&router, s, "POST", &format!("/api/bots/v1/autonomy/workers/{id}/cancel"), None).await.status, 200);
}
