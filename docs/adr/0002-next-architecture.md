# ADR 0002: next architecture, rebuilt around the memory

- Status: proposed
- Date: 2026-12-31
- Tracking issue: #379 (related: #241, #276, #301, #334)
- Replaces, once accepted: ADR 0001 §1 (bots as a feature of the server) and §2
  (bot data outside the log). The other decisions of ADR 0001 stand.

This record is design only. It changes no code and no running service.

## Decisions

1. **Same server, same database, same log.** The new core and API are added inside
   the current server. There is no second database and no data rewrite. Old and
   new apps read and write the same tables until the old one is removed.
2. **Every change to a folder, note, task or exchange is an event of the log.**
   The card and bot tables stay, as projections of the log. Existing rows get one
   import event each.
3. **Safety net first.** Today one unknown event kind makes the whole log
   unreadable (`events_after_on` in `crates/core/src/store.rs`). A tolerant reader
   ships before any new kind is written. Without it there is no rollback.
4. **Four objects:** folder, note, task, exchange. Data tables are the structured
   form of notes and stay core, with the same write API.
5. **One command list.** HTTP, MCP and the command line are generated from it. An
   assistant sees 24 tools (plus 4 for health) instead of 78.
6. **The external write contract is frozen:** endpoint, keys, scopes, tool names,
   arguments and answers.
7. **Forms and widgets are data, never code.** Mini apps and dashboards are
   replaced by forms and a folder state panel.
8. **The bot runner is a separate program.** It reaches memory only through the
   API, with a short-lived token per run. One rootless container per bot desk.
9. **Voice leaves the core** and becomes an optional module. Nothing is deleted.

## 1. User stories and non-goals

Stories (#379):

1. One memory for every assistant; nothing is remembered outside it.
2. One top bot to talk to; it delegates and reports back.
3. The organisation works like a small company: a folder is a bot, with a
   reusable job profile, a strict hierarchy and mentions between bots.
4. In each folder: a chat where rules are set, one todo list, the memory.
5. Bots really work: a desk with files and a browser the owner can watch and take
   over; they move forward alone, follow up, and show who is working.
6. Fast on a phone, with notifications.
7. Plug in tools and models; runs on the owner's own machines.

Non-goals:

- No agent engine of our own, no engine installer, no home-made process sandbox.
- No HTML or script written by a bot or a note is ever executed.
- No native mobile app. No second memory, no second task list.
- No hosted multi-tenant service. Existing accounts and invitations stay.
- No new feature in the current app during the migration; outage fixes only.
- No deletion of user data at any step.

## 2. The four objects

| Object | What it is | Events in the log | Read model (table) |
|---|---|---|---|
| Folder | A node of the tree. It is a bot: settings, job profiles, forms, state panel | `space_created`, `space_labeled`, `space_retired`, `alias_defined` (existing); `folder_configured`, `form_saved`, `form_retired` (new) | `bots`, `bot_settings` |
| Note | A fact or a law, inherited down the tree. Files are attached to it. Tables are its structured form | `note_*`, `file_*`, `base_*`, `row*` (existing) | replayed state, as today |
| Task | One list per folder (#334) | `task_saved`, `task_commented` (new) | `cards`, `ticket_meta`, `card_comments`, `card_deps` |
| Exchange | Chat messages, delegations, runs, approvals, widget answers | `message_posted`, `run_changed`, `approval_decided`, `widget_posted`, `widget_answered` (new) | `bot_messages`, `bot_runs` |

Rules:

- **Folder and job profile (#301).** A profile is itself a folder under the
  general root (`Roles/<name>`): its laws are its notes, its defaults are its
  settings. A folder wears profiles by link, so editing one updates every wearer.
  No fifth object.
- **Laws (#276).** They stay where they are, as rows of the `laws-and-truths`
  table, and are read and written through the note commands. A truth reads as a
  law; no row is rewritten. A child can add, never remove or weaken.
- **Tasks.** The folder's source is either native or a connected repository
  (#268), never both. Claims and leases are temporary and stay in `card_claims`,
  not in the log.
- **Delegation.** The top bot is the bot of the root folder. It hands work over
  with `ask`; the server routes it, the reply comes back as a message, and the
  current depth limit of 4 stays. A mention is an `ask`.
- **Exchanges.** The log holds turns and outcomes, not token streams. Messages are
  projected to SQL only and are not loaded into the in-memory state, so chat
  volume does not slow memory reads.
- **Write order.** One transaction appends the event and updates the projection,
  inside the core write functions, so changes made in the old app are logged too.
  A `reconcile` command compares both and appends what is missing (needed after a
  rollback, when old code wrote a table without an event).
- **Imports.** The payload of an import event carries the source table and row id
  (unique, so the backfill can be replayed), the original author and the original
  time.
- **Never in the log:** passwords, keys, sessions, tokens, sealed secrets.

## 3. Forms and widgets

A **widget** is one JSON value from a fixed catalogue, checked by the server and
drawn by the app. The catalogue starts from the kinds already in the code
(`crates/server/src/bots/widget.rs`, #241): choices, approval, task card, table,
bar and line chart, form, note card, task list, code or diff, attachment; plus a
single figure.

A **form** is a named widget definition saved in a folder and inherited:

```json
{ "name": "expense", "title": "Add an expense",
  "fields": [
    { "name": "date", "type": "date", "required": true },
    { "name": "amount", "type": "number", "required": true, "min": 0 },
    { "name": "category", "type": "choice", "options": ["home", "travel"] } ],
  "target": { "base": "<table id>" } }
```

- Field types: `text`, `long_text`, `number`, `integer`, `bool`, `date`,
  `choice`, `multi_choice`. They stay flat and primitive, so a form can later be
  offered to an external client through
  [MCP elicitation](https://modelcontextprotocol.io/specification/2026-07-28/client/elicitation),
  whose form mode is limited to flat objects of simple types.
- People fill it from the folder panel or the chat. A bot shows it in chat
  (`widget_show`), can fill it (same checks) and reads answers (`widget_read`).
- An answer is a table row, written with the table rules, plus a
  `widget_answered` event.
- [MCP Apps](https://modelcontextprotocol.io/extensions) (stable extension for
  interactive UI) is not adopted: it ships HTML. Names are aligned where free.

**Folder state panel** replaces dashboards: a declared list of blocks, inherited:
tasks by state, bots at work (only proven runs), latest activity, figures from
tables, checks of a linked repository.

| Existing | Becomes |
|---|---|
| Dashboard manifests (`*.dashboard.json` and imported ones) | Panel blocks. They are already declarative and computed by the server, so that computation is kept. Board blocks become the task view, input blocks become forms |
| HTML mini apps (`*.app.html`) | One form per input, panel blocks for the figures, rewritten one by one. Custom drawings have no equivalent. The files stay stored and downloadable |
| Mini app host (`/apps/<name>`, isolated frame) | Kept until each mini app is replaced or given up by the owner |

## 4. One command list

A single registry in Rust (today's `commands::COMMANDS`, extended to everything)
declares for each command: name, input and output schema, audience (app,
assistant, bot, ingest, runner), and whether it reads or destroys. It generates
the HTTP API (`POST /api/v1/<command>`, `GET /api/v1/events` for live updates),
the MCP tool list (HTTP and STDIO) and the command line. Perimeter, approval and
journal are applied once, in the registry. Handlers hold no transport code.

Tools offered to an assistant or a bot:

| New tool | Replaces |
|---|---|
| `start` | `start`, `status`, `whoami`, `access`, `aide` |
| `folders` | `spaces`, `spaces_list`, `stats`, `dashboards`, `dashboard_snapshot` |
| `folder_save` | `space_create`, `space_move`, `alias_set`, `alias_remove`, `daily_alias_set`, `regles_lire`, `regles_modifier`, `regles_annuler` |
| `recall` | `recall`, `list`, `tags`, `memory_search` |
| `read` | `read`, `history`, `daily_read`, `memory_read` |
| `remember` | `remember`, `remember_many`, `supersede`, `daily_append`, `memory_write` |
| `note_set` | `pin`, `tags_set`, `move`, `confirm` |
| `retire` (also restores) | `retire`, `restore`, `memory_retract`, `space_retire`, `base_retire`, `base_drop`, `file_retire`, `card_retire` |
| `file_put` | `file_put` |
| `file_get` | `file_get`, `file_list` |
| `base_list`, `base_rows`, `base_create`, `base_add`, `base_update` | same names; `base_create` also covers `view_set` |
| `tasks` | `card_list`, `card_next`, `card_read`, `todo` |
| `task_save` | `card_add`, `card_move`, `card_assign`, `card_block`, `card_unblock` |
| `task_claim` | `card_claim`, `card_renew`, `card_release` |
| `task_comment` | `card_comment` |
| `ask` (message another folder's bot) | new |
| `messages` | new |
| `form_save`, `widget_show`, `widget_read` | new |
| Health, only where granted: `health_ingest`, `health_day`, `health_statuses`, `health_status_set` | same names, plus `health_status_end` |

What leaves the list:

- **App and command line only:** `keys_list`, `storage_list`, `import_status`,
  `anomalies`.
- **Removed with the feature:** `janitor_status`, `janitor_run`,
  `janitor_review`, `review` (stale notes become a recall filter),
  `health_ingest_notes` (one-off migration).
- **Voice module:** `voice_tasks`, `voice_task`, `voice_upload_start`,
  `voice_settings`.

Health keys keep their current tool list, unchanged.

Old names keep being answered but are no longer listed (the server already does
this for five older names, `SUPERSEDED` in `crates/server/src/mcp.rs`). Calls are
counted by name; an alias is removed after 30 days without a call.

**Frozen contract for external writers**, never removed without the writer's
own update:

- `/mcp` over Streamable HTTP, `Authorization: Bearer`, current keys, scopes and
  folder grants, both current public addresses.
- `health_ingest`, `health_status`, `health_statuses`, `health_symptoms`,
  `health_targets`, `health_raw_put`, `file_put`, `base_list`, `base_rows`,
  `base_add`, `base_update`, `retire` on a row (`base_retire`).
- The `initialize` handshake of revision 2025-06-18. The latest MCP revision,
  2026-07-28,
  [removes it, with sessions](https://modelcontextprotocol.io/specification/2026-07-28/changelog),
  and lets a server
  [serve both generations](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning).
  The server must do both.
- A contract test suite recorded from the current release runs against every
  candidate build.

## 5. Bot runner

```mermaid
flowchart LR
  P[Phone and web app] --> S[Server: log, tables, API]
  A[External assistants and apps] --> S
  R[Runner] -- outbound only: claim, report --> S
  R --> D1[Desk container, folder A]
  R --> D2[Desk container, folder B]
  D1 -- MCP with run token --> S
  D2 -- MCP with run token --> S
```

- The runner is its own program, under its own system user, on the same machine
  or another. It opens the connections; the server needs no way in.
- It holds a **runner key**: claim runs of the folders it is enrolled for, report
  events. It reads neither the database nor the data folder.
- For each run the server issues a **run token**: that folder's perimeter (subtree
  and direct parent, as ADR 0001 §4), the bot's tool ceiling, an expiry. It is
  revoked at the end of the run. Every write is journaled with the bot as author.
- Scheduling stays in the server: the queue is the set of feasible tasks. Claim,
  lease and heartbeat reuse the task claim rules. Global pause and stop stay.
- **Desk:** one [rootless Podman](https://github.com/containers/podman/blob/main/docs/tutorials/rootless_tutorial.md)
  container per bot, started on demand, with one persistent volume (files,
  browser profile, engine sessions). Docker is not the default: its own
  documentation says
  [only trusted users should control its daemon](https://docs.docker.com/engine/security/).
- Container settings ([`podman run`](https://docs.podman.io/en/latest/markdown/podman-run.1.html)):
  no capabilities, `no-new-privileges`, read-only image, memory, CPU and process
  limits, no host folder, no container socket. The browser runs as a separate
  non-root user with a seccomp profile, as
  [Playwright advises for untrusted sites](https://playwright.dev/docs/docker).
- **Owner takeover:** the app asks the server, which relays to the runner. Screen
  frames and input use the DevTools protocol
  ([screencast](https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast),
  [input](https://chromedevtools.github.io/devtools-protocol/tot/Input/)). The
  debugging port is never published.
- **Engines** are the official command line programs, pinned in the desk image and
  used as they are (for example
  [Claude Code headless](https://code.claude.com/docs/en/headless)). The sign-in
  happens inside the desk. Files found in a desk must not add tool servers (the
  same page warns that headless mode loads project tool servers).
- **One memory:** engine memory features are off and their known memory paths are
  temporary folders, thrown away with the container.
- **Plug-in tools:** the current registry and its tighten-only grants per folder
  stay; the runner writes them into the engine configuration, and a tool that
  writes still asks for approval in chat.

### Security boundary

| Zone | Trust | Holds |
|---|---|---|
| Server | trusted | data, keys, perimeter, approvals, journal |
| Runner host | limited | runner key, desk volumes, live run tokens |
| Inside a desk (engine, browser, web pages, model output) | untrusted | one run token, its own files and sign-ins |

It replaces the current sandbox (Landlock, seccomp, resource limits around a
child of the server), the STDIO memory process with its pipe relay, the memory
write guard and the engine installer. The perimeter checks of the server stay.

Residual risks, stated plainly:

- A container
  [shares the host kernel](https://docs.docker.com/get-started/docker-concepts/the-basics/what-is-a-container/).
  For sensitive folders, run the runner on a separate machine or under
  [gVisor](https://gvisor.dev/docs/).
- A desk has outbound internet. A bot steered by hostile text can send out what it
  can read. This is weaker than the current "no network by default" for tool
  servers. Mitigations: narrow perimeter, bots off by default on folders with
  health or money data, host firewall blocking the local network and the host.
- The bot of a desk can read that desk's engine sign-in and browser cookies.
- Rootless networking has
  [limits](https://github.com/containers/podman/blob/main/rootless.md). Network
  blocking is proven by test in step 4, not assumed.

## 6. Mapping of the current system

### Tables (all 63 of an account database)

"Drop" happens only in step 6, after an export, and only for empty, derived or
replaced tables.

| Tables | Fate |
|---|---|
| `events` | **Keep.** The truth |
| `accounts`, `identities`, `api_keys`, `sessions`, `recovery_codes`, `invites`, `onboarding_windows`, `oauth_clients`, `oauth_codes`, `oauth_tokens` | **Keep.** Sign-in and access, outside the log |
| `settings`, `schema_version` | **Keep.** Folder-level settings (write rules, folder names) move to Folder |
| `anomalies`, `anomaly_tips` | **Keep.** Journal of refused calls |
| `sqlite_sequence` | SQLite internal |
| `bots`, `bot_settings` | **Folder** projection |
| `bot_todo_source`, `card_boards`, `autonomy_folders`, `autonomy_modes`, `autonomy_control`, `autonomy_triggers` | Merge into **Folder** settings (source, mode, on/off, pause, schedule), then drop |
| `mcp_servers`, `mcp_secrets`, `mcp_tools`, `mcp_grants` | **Keep.** Plug-in tools of a folder |
| `cards`, `ticket_meta`, `card_comments`, `card_deps` | **Task** projection; `ticket_meta` folds into `cards` at step 6 |
| `card_claims` | **Keep.** Temporary leases |
| `card_history` | **Keep**, append only; still written while the old app exists |
| `autonomy_tickets`, `autonomy_goals` | Merge into **Task** (wait-until, failures, parent task), then drop |
| `bot_messages`, `bot_runs` | **Exchange** projection |
| `bot_messages_fts`, `bot_messages_fts_data`, `bot_messages_fts_idx`, `bot_messages_fts_docsize`, `bot_messages_fts_config` | **Keep.** Search index, rebuildable |
| `bot_audit`, `mcp_calls`, `autonomy_runs`, `autonomy_workers`, `autonomy_events`, `autonomy_journal`, `autonomy_ledger` | Merge into **Exchange** events (usage and cost are derived from runs), then drop |
| `autonomy_limits`, `autonomy_pools`, `autonomy_pool_flags` | One inherited spending cap per folder, then drop |
| `autonomy_rates`, `autonomy_quota`, `autonomy_harness_state`, `bot_providers` | **Runner** configuration and state, then drop |
| `bots_schema_version` | Drop with the old bots module |
| `providers`, `proposals` | Cleanup assistant: export, then drop (suggestions were never acted on) |
| `voice_tasks`, `voice_settings`, `voice_keys` | **Keep** with the voice module |

Of the `autonomy_*` tables only `autonomy_modes` holds rows today. The autonomy
engine has no live history to carry over.

Outside the account database: file blobs stay unchanged; `derive.db`
(thumbnails) and `replay.db` (replayed writes) are rebuildable or temporary.

### Features

| Feature | Fate |
|---|---|
| Notes, history, tags, pins, links, aliases, duplicate and personal-data checks | Keep (note) |
| Tables, computed views, health ingestion | Keep (note, structured) |
| Files and thumbnails | Keep (attached to notes) |
| Daily journal page | Merge into note (a view by date) |
| Cards, board, repeats, tasks table, todo notes | Merge into task |
| Laws and write rules | Merge into note (laws) and folder (rules) |
| Dashboards, mini apps | Folder panel and forms (§3) |
| Server-rendered pages (`site.rs` and friends) and the bots web app | One new web app, mobile first, installable, with [Web Push](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/); old pages dropped |
| Sign-in, passkeys, two-factor, keys, OAuth, invitations | Keep |
| Encryption, backups, export, import, Markdown projection | Keep |
| Code map, connections graph | Drop as pages; data stays. A code map can return as a panel block |
| Cleanup assistant (janitor) | Drop; a bot with a task does this |
| Engine installer and sign-in pages, sandbox, STDIO bot memory, terminal | Replaced by the runner |
| Autonomy engine | Reduced to queue, schedule, caps, pause |
| Watchdog, rate limit, front buffer, replay protection | Keep; operations, not product |
| Voice and transcription endpoint | Optional module, off unless used. Last transcription task on 2026-12-23; the only active voice key was never used |

## 7. Migration

Each step ends on its check. Database changes are **additive only** until step 6.

| Step | Content | Done when | Rollback |
|---|---|---|---|
| 1 | This record. Freeze of new features | Record accepted | none needed |
| 2a | In the current server: tolerant log reader, contract tests of external writes, comparison tool | On a copy with an unknown event, everything reads and the hash chain verifies; contract tests pass on the live release | Previous binary |
| 2b | Core, command registry, new API, verified on a copy of the data | Note by note (id, folder, versions, status, tags, links, pin, text hash), row by row, file by file (hash) and task by task: **zero difference** between old and new reads | Nothing live changed |
| 2c | Deploy beside the old API; start writing task and exchange events; backfill | Backfill count equals row count; `reconcile` reports zero; rows from the external app arrive the next day; restore drill passed | Binary of 2a; new events are skipped, tables unchanged |
| 3 | New web app at a separate address: chat, todo, memory of one folder, on a phone, notifications | The owner does daily work in that folder for 7 days without the old app (proposed duration) | Old app stays the default |
| 4 | Runner on one pilot folder | A task yields a branch or file that survives a restart; a bot asks with a widget and uses the answer; takeover works from a phone; from inside a desk, the data folder, the host, the local network and an unrelated folder are all refused | Turn the runner off for the folder; old chat code is still there |
| 5 | Switch folder by folder; panels, forms, mini app rewrites | Every folder switched; no call to an old page or old tool name for 30 days; each mini app and dashboard replaced or given up | Switch the folder back |
| 6 | Delete old code, then drop replaced tables | Release built without it passes contract and comparison tests; backup restore verified again | Keep the last release with the old code, built with the tolerant reader |

**Pilot.** First a new folder with a throwaway repository, then one real folder
with code, no health, money or client data, where a failure costs nothing.

**Old code is deleted only at step 6:** server-rendered pages, old dashboard and
mini app hosts, sandbox, engine installer, STDIO bot memory, autonomy engine,
cleanup assistant, unused tool aliases. The log reader, the data and the voice
module stay.

## 8. Open questions for the owner

1. Bot conversations: kept for good like notes (proposed), or must you be able to
   erase one completely? An append-only log cannot erase, so the answer is needed
   before step 2c.
2. Some of your own pages draw things that forms and simple charts cannot. Is it
   acceptable to lose those drawings (the files are kept)?
3. After the test folder, which real folder should the first bot work in?

## Sources

Official project and vendor documentation, and protocol specifications, read on
2026-12-31; linked where used. The DevTools and `podman run` pages were checked
through a documentation index. The statements about the current system come from
the source at `43bef28` and from the schema and row counts of the live database
(read only; no content read). Durations (7 and 30 days) and the tool counts of the
new list are design choices, not measurements.
