// SPDX-License-Identifier: AGPL-3.0-only
//! Autonomy engine of the bots module: storage and decision logic (#217, #251, #225).
//!
//! Work keeps moving without anyone prompting it. This crate holds the part that has no
//! process in it: the durable tables, the queue over the existing tickets, the persisted
//! triggers, the watchdog rules and the pacing rules. All of it takes the time as an argument
//! (seconds since the epoch), so every rule is tested with a fake clock. The server crate
//! (`bots::autonomy`) runs the loops that apply these rules.
//!
//! The tables are added by schema version 6 and only add tables: an older build opens the
//! database unchanged. Nothing here writes a card except through the ticket operations of
//! [`crate::tickets`], so the card board, the journal and the lease rules stay the only truth.
//!
//! - [`modes`]: plan, exec or hybrid: what a bot may take, and the default that its place in the tree gives.
//! - [`queue`]: which tickets are feasible, in which order, within which caps; per-ticket
//!   flags (later, on hold, back-off); the supervision record of a run.
//! - [`schedule`]: interval, cron and event triggers, persisted with their next fire time.
//! - [`watchdog`]: the pure rules that find stuck work, and the short journal.
//! - [`pacing`]: the usage ledger, the caps and the decision go, slow down or stop.
//! - [`control`]: pause, resume, the kill switch, the heartbeat and the status snapshot.
//! - [`budgets`]: pools per folder, allocated by the parent, and what a manager may do with them.
//! - [`workers`]: disposable workers that a manager creates for one task.
//! - [`goals`]: what the owner tells the Veilleur: durable goals, their plan ticket, their progress.

pub mod clock;
pub mod control;
pub mod goals;
pub mod pacing;
pub mod queue;
pub mod modes;
pub mod budgets;
pub mod workers;
pub mod schedule;
pub mod watchdog;

pub use clock::{Clock, FakeClock, SystemClock};

pub(crate) const UP: &str = r#"
-- One row per account: the switches and the heartbeat. A missing row means running with defaults.
CREATE TABLE IF NOT EXISTS autonomy_control (
    account TEXT PRIMARY KEY,
    paused INTEGER NOT NULL DEFAULT 0 CHECK (paused IN (0, 1)),
    killed INTEGER NOT NULL DEFAULT 0 CHECK (killed IN (0, 1)),
    global_cap INTEGER NOT NULL DEFAULT 2 CHECK (global_cap >= 0),
    run_once INTEGER NOT NULL DEFAULT 0 CHECK (run_once IN (0, 1)),
    history_cursor INTEGER NOT NULL DEFAULT 0,
    journal_cursor INTEGER NOT NULL DEFAULT 0,
    last_tick_at INTEGER,
    last_tick_note TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL DEFAULT 0,
    updated_by TEXT NOT NULL DEFAULT ''
);
-- Per folder: whether autonomous work is on, and how many runs may go at once there.
CREATE TABLE IF NOT EXISTS autonomy_folders (
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    max_concurrent INTEGER NOT NULL DEFAULT 1 CHECK (max_concurrent >= 0),
    PRIMARY KEY (account, space)
);
-- The mode of the bot of a folder: what the owner set, and what applies (see `modes.rs`).
CREATE TABLE IF NOT EXISTS autonomy_modes (
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    explicit TEXT CHECK (explicit IS NULL OR explicit IN ('plan', 'exec', 'hybrid')),
    effective TEXT NOT NULL CHECK (effective IN ('plan', 'exec', 'hybrid')),
    source TEXT NOT NULL,
    PRIMARY KEY (account, space)
);
-- What a card has no column for, as far as autonomous work goes.
CREATE TABLE IF NOT EXISTS autonomy_tickets (
    card_id TEXT PRIMARY KEY,
    account TEXT NOT NULL,
    milestone TEXT,
    kind TEXT NOT NULL DEFAULT 'exec' CHECK (kind IN ('exec', 'plan')),
    on_hold INTEGER NOT NULL DEFAULT 0 CHECK (on_hold IN (0, 1)),
    not_before INTEGER,
    wake_at INTEGER,
    strikes INTEGER NOT NULL DEFAULT 0 CHECK (strikes >= 0),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    last_run_id INTEGER,
    last_outcome TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS autonomy_tickets_by_account ON autonomy_tickets (account);
-- The supervision record of one autonomous run: what the watchdog reads.
CREATE TABLE IF NOT EXISTS autonomy_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    card_id TEXT NOT NULL,
    bot_run_id INTEGER,
    harness TEXT NOT NULL,
    credential TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'starting'
        CHECK (state IN ('starting', 'running', 'finished', 'failed', 'cancelled', 'orphaned')),
    holder TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    last_event_at INTEGER NOT NULL,
    finished_at INTEGER,
    owner_pid INTEGER,
    owner_start INTEGER,
    child_pid INTEGER,
    child_start INTEGER,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    outcome TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS autonomy_runs_live ON autonomy_runs (account, state);
CREATE INDEX IF NOT EXISTS autonomy_runs_by_card ON autonomy_runs (card_id, id);
-- Persisted triggers: interval, cron and event.
CREATE TABLE IF NOT EXISTS autonomy_triggers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    kind TEXT NOT NULL CHECK (kind IN ('interval', 'cron', 'event')),
    spec TEXT NOT NULL CHECK (length(spec) > 0),
    action TEXT NOT NULL DEFAULT 'pass' CHECK (action IN ('pass', 'ticket', 'planning')),
    space TEXT,
    payload TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(payload)),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    missed TEXT NOT NULL DEFAULT 'run_once' CHECK (missed IN ('skip', 'run_once')),
    next_fire_at INTEGER,
    last_fire_at INTEGER,
    last_card_id TEXT,
    fires INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    UNIQUE (account, name)
);
-- Events that event triggers listen to. Ticket events are read from the card journal by a
-- cursor, not written here; webhooks and runs that finished are.
CREATE TABLE IF NOT EXISTS autonomy_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (length(kind) > 0),
    subject TEXT NOT NULL DEFAULT '',
    payload TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(payload)),
    created_at INTEGER NOT NULL,
    consumed_at INTEGER
);
CREATE INDEX IF NOT EXISTS autonomy_events_open ON autonomy_events (account, consumed_at, id);
-- The short journal: one line per decision of the engine.
CREATE TABLE IF NOT EXISTS autonomy_journal (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    at INTEGER NOT NULL,
    kind TEXT NOT NULL,
    subject TEXT NOT NULL DEFAULT '',
    line TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS autonomy_journal_by_account ON autonomy_journal (account, id);
-- What the owner tells the Veilleur: a goal, with the ticket that plans it.
CREATE TABLE IF NOT EXISTS autonomy_goals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    owner TEXT NOT NULL,
    text TEXT NOT NULL CHECK (length(trim(text)) > 0),
    status TEXT NOT NULL DEFAULT 'planning'
        CHECK (status IN ('planning', 'active', 'paused', 'done', 'cancelled')),
    priority INTEGER NOT NULL DEFAULT 0,
    folders TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(folders)),
    budget_cap_micro INTEGER CHECK (budget_cap_micro IS NULL OR budget_cap_micro >= 0),
    currency TEXT NOT NULL DEFAULT 'EUR',
    plan_card TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS autonomy_goals_by_account ON autonomy_goals (account, status);
-- Usage ledger and caps (pacing).
CREATE TABLE IF NOT EXISTS autonomy_ledger (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    run_id INTEGER,
    card_id TEXT,
    space TEXT,
    harness TEXT NOT NULL,
    credential TEXT NOT NULL DEFAULT '',
    at INTEGER NOT NULL,
    input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (input_tokens >= 0),
    output_tokens INTEGER NOT NULL DEFAULT 0 CHECK (output_tokens >= 0),
    cost_micro INTEGER CHECK (cost_micro IS NULL OR cost_micro >= 0)
);
CREATE INDEX IF NOT EXISTS autonomy_ledger_by_time ON autonomy_ledger (account, at);
CREATE INDEX IF NOT EXISTS autonomy_ledger_by_card ON autonomy_ledger (card_id);
CREATE INDEX IF NOT EXISTS autonomy_ledger_by_space ON autonomy_ledger (account, space, at);
CREATE TABLE IF NOT EXISTS autonomy_limits (
    account TEXT NOT NULL,
    scope TEXT NOT NULL CHECK (scope IN ('global', 'harness', 'credential')),
    key TEXT NOT NULL DEFAULT '',
    period TEXT NOT NULL CHECK (period IN ('day', 'week')),
    max_tokens INTEGER CHECK (max_tokens IS NULL OR max_tokens >= 0),
    max_cost_micro INTEGER CHECK (max_cost_micro IS NULL OR max_cost_micro >= 0),
    soft_percent INTEGER NOT NULL DEFAULT 80 CHECK (soft_percent BETWEEN 1 AND 100),
    PRIMARY KEY (account, scope, key, period)
);
-- Pools of the folders: what a parent allocated to a folder, per period (budgets.rs).
CREATE TABLE IF NOT EXISTS autonomy_pools (
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    period TEXT NOT NULL CHECK (period IN ('day', 'week')),
    max_tokens INTEGER CHECK (max_tokens IS NULL OR max_tokens >= 0),
    max_cost_micro INTEGER CHECK (max_cost_micro IS NULL OR max_cost_micro >= 0),
    soft_percent INTEGER NOT NULL DEFAULT 80 CHECK (soft_percent BETWEEN 1 AND 100),
    PRIMARY KEY (account, space, period)
);
CREATE TABLE IF NOT EXISTS autonomy_pool_flags (
    account TEXT NOT NULL,
    space TEXT NOT NULL,
    paused INTEGER NOT NULL DEFAULT 0 CHECK (paused IN (0, 1)),
    slow INTEGER NOT NULL DEFAULT 0 CHECK (slow IN (0, 1)),
    updated_by TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account, space)
);
-- Disposable workers: runs with a temporary identity, created by a manager (workers.rs).
CREATE TABLE IF NOT EXISTS autonomy_workers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    creator TEXT NOT NULL,
    creator_worker INTEGER,
    depth INTEGER NOT NULL DEFAULT 1,
    space TEXT NOT NULL,
    ticket TEXT,
    task TEXT NOT NULL,
    harness TEXT NOT NULL,
    model TEXT,
    tools TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(tools)),
    roles TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(roles)),
    max_tokens INTEGER,
    max_cost_micro INTEGER,
    wall_secs INTEGER NOT NULL,
    ttl_until INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'created' CHECK (state IN ('created', 'running', 'reported', 'disposed')),
    outcome TEXT NOT NULL DEFAULT '',
    result TEXT NOT NULL DEFAULT '',
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    bot_run_id INTEGER,
    owner_pid INTEGER,
    owner_start INTEGER,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    last_event_at INTEGER,
    finished_at INTEGER,
    disposed_at INTEGER
);
CREATE INDEX IF NOT EXISTS autonomy_workers_live ON autonomy_workers (account, state);
CREATE TABLE IF NOT EXISTS autonomy_rates (
    account TEXT NOT NULL,
    harness TEXT NOT NULL,
    input_micro_per_mtok INTEGER NOT NULL CHECK (input_micro_per_mtok >= 0),
    output_micro_per_mtok INTEGER NOT NULL CHECK (output_micro_per_mtok >= 0),
    PRIMARY KEY (account, harness)
);
CREATE TABLE IF NOT EXISTS autonomy_quota (
    account TEXT NOT NULL,
    harness TEXT NOT NULL,
    credential TEXT NOT NULL DEFAULT '',
    used_permille INTEGER NOT NULL CHECK (used_permille >= 0),
    resets_at INTEGER,
    observed_at INTEGER NOT NULL,
    PRIMARY KEY (account, harness, credential)
);
CREATE TABLE IF NOT EXISTS autonomy_harness_state (
    account TEXT NOT NULL,
    harness TEXT NOT NULL,
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    hold_until INTEGER,
    last_error TEXT NOT NULL DEFAULT '',
    last_start_at INTEGER,
    PRIMARY KEY (account, harness)
);
"#;

pub(crate) const DOWN: &str = r#"
DROP TABLE IF EXISTS autonomy_harness_state;
DROP TABLE IF EXISTS autonomy_quota;
DROP TABLE IF EXISTS autonomy_rates;
DROP TABLE IF EXISTS autonomy_workers;
DROP TABLE IF EXISTS autonomy_pool_flags;
DROP TABLE IF EXISTS autonomy_pools;
DROP TABLE IF EXISTS autonomy_limits;
DROP TABLE IF EXISTS autonomy_ledger;
DROP TABLE IF EXISTS autonomy_goals;
DROP TABLE IF EXISTS autonomy_journal;
DROP TABLE IF EXISTS autonomy_events;
DROP TABLE IF EXISTS autonomy_triggers;
DROP TABLE IF EXISTS autonomy_runs;
DROP TABLE IF EXISTS autonomy_tickets;
DROP TABLE IF EXISTS autonomy_modes;
DROP TABLE IF EXISTS autonomy_folders;
DROP TABLE IF EXISTS autonomy_control;
"#;
