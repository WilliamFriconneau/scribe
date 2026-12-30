# Autonomy engine of the bots module

> **Status: engine and routes implemented behind `ARCULA_BOTS_AUTONOMY=1`.** Tickets #217 (claim
> loop and triggers), #251 and #225 (limits and budgets). The routes below are the contract that
> the interface (the Veilleur screen: chat, goals, pacing, heartbeat) is written against.

The point of the engine is one sentence: **work keeps moving without anyone prompting it.** It
finds the next feasible ticket, wakes the bot of its folder, requires the run to end with a state
change, detects work that is stuck, and keeps its spending under caps. It lives in the server
process; no external cron is needed. A systemd timer is only a backstop (see the end).

Everything the engine knows is in the account database (tables `autonomy_*`, schema version 6 of
the bot tables, tables only). A restart loses nothing.

## What a pass does

The loop wakes every 10 seconds, or at once when a run ends or a webhook arrives, and does for
each account, in this order:

1. **Kill switch.** Set (row or file): every run is asked to stop, nothing starts.
2. **Leases.** Expired leases go back to `open` (the ticket rule, run on a timer instead of on
   the next ticket operation).
3. **Watchdog.** Findings are acted on and journaled, one short line each.
4. **Sources and triggers.** Ticket events are read from the card journal, note events from the
   event journal, then the due triggers fire.
5. **Wake-up.** Waiting tickets whose wake-up time has come are opened again.
6. **Start.** Feasible tickets are started under the caps and the pacing.
7. **Heartbeat.** The time and a note are written (see `last_tick_at`).

## The queue

There is no second queue: the queue is the set of tickets that are feasible now. A ticket is
feasible when all of these hold:

- it is `open`, or in progress with no live lease (abandoned);
- it has no hold (`waiting`, `needs_you`) and no block;
- everything it waits on is done, and it has no open child ticket;
- it is not marked `later` or on hold, and is not backing off after failures;
- its folder has autonomy on and a **bound harness** (a provider set in the settings of the bot
  of the folder; the implicit default does not count);
- its goal, if any, is not paused, cancelled or over budget;
- its folder's mode takes its kind of ticket (see Modes).

Order: goal priority or card priority (the higher), then age. Caps: a **global cap** (default 2
runs at once) and a **cap per folder** (default 1). Both are counted over the live runs.

**The lease** is the one of the tickets: 30 minutes, held as `bot:<folder>`. A run renews it
at every beat while it is active; a run that goes silent stops renewing, so the lease runs out and
the ticket is released. Nobody else may take a held ticket.

**Never started:** tickets in the `later` milestone, tickets on hold, tickets of a folder with
autonomy off. Mark them with `PUT autonomy/tickets/{id}`.

## A run

1. The engine claims the ticket as `bot:<folder>` and opens the supervision record.
2. It runs the bot of the folder, in the sandbox of its harness, with the **laws of the folder**
   as the system prompt and the ticket (title, details, last comments, version) as the task. The
   task goes to the provider as it is: the demo script that reads keywords in chat messages does not
   see it. The
   run shows live in the chat of the folder.
3. The run must **end with a state change** and **a short result comment**: `done` with a result,
   `needs_review`, `needs_you` with a question, or `waiting` on other tickets. A plain sentence such
   as "waiting for the tests" does not count; to wait on something outside, the bot creates a
   ticket for the check and waits on it.
4. A run that ends with its ticket still in progress gets **one more turn** that says so. If the
   ticket still does not move, it is released with a comment, a strike is counted and a back-off
   applies (10 minutes, doubling, at most 4 hours). **At three strikes it is escalated.**
5. When a run ends, a new pass starts at once: finish the task, then take the next ticket.

**Waiting has a wake-up.** A ticket that goes `waiting` gets a wake-up time (4 hours by default).
When it comes, the ticket is opened again whatever it waited on, so no ticket sleeps for good.

**Escalation.** The ticket goes to `needs_you` with the reason as its question. When the folder
has a parent folder, a ticket is also created there ("Escalated from ..."). Strikes are reset.

## The watchdog

| Finding | Fact | Action |
|---|---|---|
| `orphaned` | the process that owned the run is dead (identified by **pid and start time**) | record closed, ticket released, a surviving child stopped; no strike (a dead process is not the ticket's fault) |
| `no_event` | no event for 15 minutes | run stopped, ticket released, strike, harness held back |
| `timeout` | a run lasts more than 45 minutes | same |
| `child_dead` | the harness process reported by the adapter is gone and the run is silent for 1 minute | same |
| `lease_lost` | the run is live but its lease is gone or expired | run stopped |
| `stranded` | a ticket is in progress for a bot with no run behind it (2 minutes of grace) | released |
| `loop` | 3 strikes, or 8 attempts on one ticket | escalated |

**Unknown is not dead.** A process whose state cannot be read is never the reason for an action.
A run that was asked to stop and does not is dropped after 30 seconds.

## Triggers

Persisted, with the next fire time, so a restart finds what came due and catches up.

| Kind | Spec | Example |
|---|---|---|
| `interval` | seconds or `s`, `m`, `h`, `d` (10 seconds to 30 days) | `5m` |
| `cron` | five fields, UTC | `0 9 * * 1` |
| `event` | `ticket_created`, `ticket_changed`, `run_finished`, `note_changed`, `webhook:<name>` | |

`ticket_changed` counts moves made by a person or the system; the bots' own moves are not
counted (`run_finished` covers them). Defaults, created on the first pass: a safety-net interval
of 5 minutes and the three ticket and run events, all running a pass.

An action is `pass` (run a pass now) or `ticket` (create a ticket in a folder from a title and a
body, unless the one made last time is still open: a routine that has work on a schedule).

**Missed runs.** `run_once` (default) fires once however many occurrences were missed and says
how many in the journal. `skip` fires only if the trigger is at most 2 minutes late.

## Pacing and budgets

**What is counted.** Each finished run writes one ledger row: harness, credential (the
`credential_ref` of the provider, the account of the harness), tokens in and out, cost.

**Cost is an estimate.** It is tokens times a rate that the owner sets per harness
(`PUT autonomy/rates`, millionths of a currency unit per million tokens). It is **not** what a
subscription is billed: a flat subscription costs the same whatever is used. When a harness has
no rate, the cost of its rows is unknown, never zero. The engine does not convert currencies: the
rates, the caps and the goal budgets are all in the one unit the owner uses.

**Caps.** A cap has a scope (`global`, one `harness`, one `credential`), a period (`day` or `week`,
UTC calendar windows; the week starts on Monday), a maximum of tokens, of cost or both, and a
soft threshold (80 % by default).

- At the soft threshold the engine **slows down**: one run at a time for that harness and at least
  10 minutes between two starts.
- At the cap it **stops**: nothing starts, and runs that are going are stopped (tokens of a running
  turn count before it ends). It resumes when the window ends.
- A cost cap with unknown cost **stops** (`unpriced`): a cap that cannot be measured is not met.

**Subscription quota.** A harness that can report how much of its own quota is used implements
`QuotaSource` and stores a reading (`autonomy_quota_report`: permille used, reset time). At 100 %
the harness stops until the reset (15 minutes when the reset is unknown); over the soft
threshold it slows down. A reading older than an hour is ignored. **No harness reports a quota
today**; the interface is in place and the configured caps decide.

**Failures.** A harness that fails is held back 10 minutes, doubling up to 4 hours, and freed by
its next success.

## Goals and the Veilleur

The **Veilleur** is the reserved bot at the top of the Assistants root (the dispatcher: the
general folder, or `ARCULA_BOTS_DISPATCHER_SPACE`). The owner talks to it in plain sentences:
"keep the garden ticket list moving this week", "prepare the tax papers, spend at most 5 euros".
It turns each sentence into a **goal** with the tool `goal_create`. It can also list, pause and
cancel goals (`goal_list`, `goal_update`, `goal_cancel`) and wake the bot of a folder (`bot_wake`).
The tools only exist for that bot.

A goal is a durable record: text, owner, status, priority, target folders (empty means auto), a
budget cap, and a **plan ticket** in the Veilleur's folder. The plan ticket is an ordinary
ticket: the worker loop gives it to the Veilleur, which **decomposes the goal into tickets**
assigned to branches (child tickets of the plan ticket, created in the folders that fit). If it
needs the owner it moves the plan ticket to `needs_you` with a question; the owner's answer in
the ticket reopens it.

Status: `planning` (plan ticket not done), `active`, `paused`, `done` (plan done and every
descendant done, set by the engine), `cancelled` (open descendants are put on hold).
**Progress is rolled up from the tickets** below the plan ticket.
A goal over its budget stops its tickets from starting (the cap is read from the ledger before each start, so a run that is going is not cut by it; the caps of the pacing section do cut running work).
Pausing a goal holds its tickets the same way. **Pause all** is the control `pause`; a
**folder pause** is `PUT autonomy/folders/{space}` with `enabled: false`.

## Modes: plan, exec, hybrid (#298)

Every folder's bot has a **mode**. A mode is not a role: the word *role* is kept for the permanent
reusable profiles that several bots wear (a Developer, say). A mode only says what the bot may take.

- **plan**: keeps the todo up to date, orders it, helps the person think. It **never executes**. The
  server enforces it, not the prompt: its provider session gets the read-only tools of its program
  and nothing else (the request is cut down to them), no registry MCP server is attached, and the
  queue never hands it an execution ticket. A claim or a move to `in_progress` of an execution
  ticket by a plan bot is refused by the server.
- **exec**: takes execution tickets and does the work; it does not reorder the whole todo.
- **hybrid**: does both.

**The default comes from the place in the tree, and nothing is inherited.** A root folder, and any
folder that has sub-folders, is `plan` (the planners and managers); a leaf folder is `hybrid`.
A child of a planner is not a planner. An explicit mode on a folder overrides the default
(`PUT autonomy/modes/{space}`, `scribe bots mode set`); the setting shows its source (`explicit`,
`default: root folder`, `default: has sub-folders`, `default: leaf folder`). The Veilleur is the bot
of the top of the Assistants root, so a plan bot, with the extra right to wake other bots
(`bot_wake`).

**Tickets have a kind**, `exec` by default or `plan`. A plan bot takes `plan` tickets (the plan
ticket of a goal and the planning passes), an exec bot takes `exec` tickets, a hybrid takes both.
An execution ticket in a folder of a plan bot waits for a person or is moved; the status counts it
as `not_for_role`.

**Planning passes.** Plan bots get one on a trigger, not by claiming execution work: every morning
(`planning-daily`, 06:00 UTC) and when tickets are created (`planning-on-new-tickets`). A pass is a
`plan` ticket "Planning pass" in the folder of each plan bot that has open tickets, unless one is
still open or the last one is less than an hour old. Its instructions: order the tickets by
priority, dependencies, age and budget; split the ones that are too large; flag the stale and the
duplicate ones; finish with the next three actions. Triggers with the action `planning` can be
added for one folder, whatever its mode.

## Budgets by folder (#251, #225)

Each folder holds a **pool** (tokens and cost, per day and per week) that its parent allocated to
it. The root pool comes from the account caps (the global cap of the period, from the daily cap of
an API key, the weekly quota of a subscription, or configured caps).

- **Sum rule.** The allocations to the children of a folder never add up to more than its own pool,
  and a child never gets more than its parent holds. A pool cannot be lowered under what is already
  allocated below it. Refused changes say why.
- **Spending is counted up the chain.** The spend of a folder, of its sub-folders and of its
  disposable workers is in the pool of the folder and in every pool above it.
- **A hard stop halts only the subtree that is over its cap**, and a soft slowdown near it (the
  threshold of the pool, 80 % by default) slows only that subtree. A folder with no pool is limited
  by the pools above it and by the account caps.
- **Who changes what.** A manager (a plan bot) may `set`, `pause` and `slow` its **direct children**.
  The owner and the Veilleur may change any allocation. Every change is a line of the journal with its
  author.
- **Manager tools:** `budget_status` (the tree under the manager: per folder, per period, spent,
  remaining, allocated), `budget_set`, `budget_pause`, `budget_slow`.

## Disposable workers

A manager (a plan bot) can create a **disposable worker**: a bot that lives for one task and is then
deleted. It is a run with its own temporary identity (`worker-<id>`), not a folder bot and not a
node of the tree. It works through the bot setup of a target folder (harness, model, laws) inside the
perimeter of its creator, with the role `exec`.

`worker_spawn` (tool, route `POST autonomy/workers`, CLI `scribe bots worker spawn`) needs:

| Field | Rule |
|---|---|
| `task` | required, at most 2000 characters |
| `space` | a folder inside the perimeter of the creator (its own subtree), with a harness bound |
| `max_tokens` or `max_cost` | at least one; tokens at most 2 million; never more than what the pools of the creator still hold today |
| `wall_seconds` | 10 to 3600 |
| `ttl_seconds` | 60 to 86400: the worker is reaped if it did not finish in time |
| `ticket` | optional: the ticket the result is attached to |
| `tools` | optional, **a subset of the grants of the creator** (default: all of them) |
| `roles` | optional: permanent roles the worker wears; never wider than the grants of the creator. Roles are resolved by a `RoleResolver`; none is installed yet, so every role is refused until one is |
| `harness`, `model` | default to the folder's binding; another harness must be one the account configured |

Server limits: at most 3 live workers per manager and 6 per domain (a root folder and all below it);
**no worker creates workers** (depth 1, a setting); a worker has none of the goal, budget or worker
tools and does not touch tickets.

Life: `created`, `running`, `reported`, `disposed`. When a worker ends, whatever the cause (done,
budget, time to live, kill, cancel, failure, orphan), the same happens: its result is recorded,
attached as a comment on the originating ticket under its own identity, the manager is woken (a
waiting ticket is opened again at the next pass), its spending goes to the ledger (so it counts in
the pools above it and in the global pacing, and in a goal budget through the ticket), and its
scratch workspace is deleted. The result and the transcript stay in the database and the journal
(`worker 4 disposed: workspace deleted, result kept`). The watchdog also reaps workers that are over
their time to live or whose process is gone.

## Routes

All behind the guard of the bots API (credential, origin, CSRF). Base `api/bots/v1/autonomy/`.
Errors have the usual shape.

| Route | Purpose |
|---|---|
| `GET status` | the heartbeat and the picture (below) |
| `POST control` | `{ "action": "pause" \| "resume" \| "kill" \| "run_once" }`, answers the status |
| `GET folders` | per folder: `enabled`, `max_concurrent`, queue depth, running |
| `PUT folders/{space}` | `{ "enabled": bool, "max_concurrent": int }` |
| `PUT tickets/{id}` | `{ "milestone": "later" \| null, "on_hold": bool, "not_before": int \| null }` |
| `GET goals?status=open\|all` | `{ "goals": [Goal] }` |
| `POST goals` | `{ "text", "folders"?: [], "priority"?: int, "budget_cap"?: { "amount": number, "currency": "EUR" } }`, 201 `{ "goal" }` |
| `GET goals/{id}` | `{ "goal" }` |
| `PATCH goals/{id}` | any of `text`, `priority`, `folders`, `budget_cap` (null removes), `status` (`paused` or `active`) |
| `POST goals/{id}/cancel`, `POST goals/{id}/done` | close a goal |
| `GET pacing` | `{ "limits": [...], "rates": [...], "spend_today": {...} }` |
| `PUT limits` | `{ "scope", "key", "period", "max_tokens"?, "max_cost"?, "soft_percent"? }` (no maximum removes the cap) |
| `PUT rates` | `{ "harness", "input_per_mtok", "output_per_mtok" }` |
| `GET triggers`, `POST triggers`, `DELETE triggers/{name}` | the triggers |
| `GET modes` | the mode of every folder with its source |
| `PUT modes/{space}` | `{ "mode": "plan" \| "exec" \| "hybrid" \| null }` (null goes back to the default) |
| `GET budgets` | the tree of pools with spent and remaining, per day and per week |
| `PUT budgets/{space}` | `{ "period", "max_tokens"?, "max_cost"?, "soft_percent"?, "paused"?, "slow"? }`, owner level; a rule broken answers 400 with the reason |
| `GET workers?status=all` | the disposable workers |
| `POST workers` | create a worker (`creator` absent: the owner asks; a rule broken answers 403 with the reason) |
| `POST workers/{id}/cancel` | stop a worker |
| `POST webhook/{name}` | emits the event `webhook:<name>`; the caller uses the same credential as any route |

**Goal**

```json
{ "id": 7, "text": "...", "owner": "...", "status": "active", "priority": 0,
  "folders": [], "budget_cap": { "amount": 5.0, "currency": "EUR" },
  "spent": { "amount": 1.2, "complete": true },
  "plan_ticket": { "id": "...", "state": "done" }, "question": null,
  "progress": { "total": 6, "done": 2, "in_progress": 1, "open": 2, "waiting": 0,
                "needs_you": 1, "needs_review": 0, "percent": 33 },
  "created_at": 0, "updated_at": 0 }
```

`spent.complete` is false when some usage had no rate (the amount is then a lower bound).

**Status** (`GET status`)

```json
{ "state": "running" | "paused" | "killed",
  "queue_depth": 3, "queue_by_folder": { "garden": 2 },
  "blocked": { "later": 0, "on_hold": 0, "backing_off": 0, "waiting_or_needs_you": 0, "not_for_role": 0 },
  "running": [ { "id": 1, "space": "...", "ticket": "...", "harness": "...",
                 "started_at": 0, "last_event_at": 0, "silent_seconds": 0 } ],
  "running_count": 1, "stuck_count": 0, "stuck_after_seconds": 900,
  "last_tick_at": 0, "last_tick_age_seconds": 3, "last_tick_note": "started 1, running 1",
  "next_wakeups": [ { "at": 0, "what": "trigger" | "ticket_wake" | "ticket_retry" | "lease_expiry" } ],
  "spend_today": { "window_start": 0, "by_harness": { "pi": { "day": { }, "week": { } } } },
  "pacing": [ { "limit": { }, "usage": { }, "pace": "go" | "slow" | "stop" } ],
  "goals": { "planning": 0, "active": 1, "paused": 0 },
  "workers": { "created": 0, "running": 1, "reported": 0 },
  "dispatcher": { "space": "assistants", "harness_bound": true },
  "journal": [ { "at": 0, "kind": "start", "subject": "...", "line": "..." } ],
  "now": 0 }
```

A `last_tick_age_seconds` of more than a minute or two means the loop is not running, whatever the
rest says.

## Command line

```
scribe bots autonomy status [--account A] [--json] [--check [--max-age SECONDS]]
scribe bots autonomy pause | resume | kill | run-once [--account A]
scribe bots goal add "<sentence>" [--folder F ...] [--priority N] [--budget-eur N]
scribe bots goal list [--all]
scribe bots goal done <id>
scribe bots goal cancel <id>
scribe bots folder pause | resume <space>
scribe bots mode show | set <space> plan|exec|hybrid|default
scribe bots budget show | set <space> [--period day|week] [--max-tokens N] [--max-cost N]
scribe bots worker spawn <space> "<task>" [--creator F] [--ticket ID] [--max-tokens N] [--wall-seconds N] [--ttl-seconds N]
scribe bots worker list [--all] | cancel <id>
```

The commands open the account database directly (unencrypted accounts) or, with `--url` and the
local token in `ARCULA_BOTS_LOCAL_TOKEN`, go through the routes. `pause`, `resume`, `kill` and
`run-once` only write the control row: the running server reads it on its next beat, so there is
a delay of up to the beat. `status --check` exits 0 when the heartbeat is recent, or when the engine is paused or killed on
purpose, and 2 when the heartbeat is older than `--max-age` (default 180 seconds): this is what the
backstop timer calls.

## The kill switch

Two ways, both owner-level, both stronger than a pause. `scribe bots autonomy kill` (or the
control `kill`) sets the flag in the database: every run is asked to stop and nothing starts. A file
named `autonomy.kill` in the instance directory does the same without the database, so the owner at
a shell can stop everything with `touch`. A kill **survives restarts**; `resume` lifts it. Running
tickets are given back as `open`, without a strike.

## Backstop timer

The loop needs no timer. If the owner wants an alarm anyway:

```
# scribe-autonomy-check.service
[Service]
Type=oneshot
ExecStart=/usr/local/bin/scribe bots autonomy status --check --max-age 300

# scribe-autonomy-check.timer
[Timer]
OnBootSec=5min
OnUnitActiveSec=5min
```

A failing check means the server stopped running passes. It starts nothing by itself.

## What is not verified

- No real model was called: the tests use the demo provider and scripted providers.
- No harness reports a subscription quota or its child process yet: the interfaces
  (`QuotaSource`, `ChildBoard`) exist and are tested with fakes.
- The wall clock is used by the loop; the rules are tested with a fake clock.
