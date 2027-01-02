# ADR 0002: next architecture, rebuilt around the memory

- Status: proposed
- Date: 2026-12-31
- Tracking issue: #379; step 2 is planned in #380 to #387; related: #241, #276,
  #301, #334
- Replaces, once accepted: ADR 0001 §1 (bots as a feature of the server) and §2
  (bot data outside the log). The other decisions of ADR 0001 stand.

This record is design only. It changes no code and no running service.

## Decisions

1. **Same server, same database, same log.** The new memory core lives in the
   existing `arcula-core` library (#382), with no new crate. It reads and writes
   today's log, and the current server serves the new API. There is no second
   database and no data rewrite.
2. **Every change to a folder, note, task or exchange is an event of the log.**
   The card and bot tables stay. Existing rows get one import event each.
3. **Safety net first.** Today one unknown event kind makes the whole log
   unreadable (`events_after_on` in `crates/core/src/store.rs`). A release that
   tolerates unknown kinds is in service before any new kind is written (#384).
4. **Four objects:** folder, note, task, exchange. Data tables are the structured
   form of notes and stay core, with the same write API.
5. **One command list** (#385). HTTP, MCP and the command line are generated from
   it. An assistant is offered 24 tools (plus 4 for health) instead of 78.
6. **The external write contract is frozen:** endpoint, keys, scopes, tool names,
   arguments and answers (#381).
7. **Forms and widgets are data, never code.** They and a folder state panel are
   added beside mini apps and dashboards.
8. **The bot runner is a separate program.** It reaches memory only through the
   API, with a short-lived token per run. One rootless container per bot desk.
9. **Nothing is removed.** Health, dashboards, data tables, mini apps and voice
   stay in place until the owner decides. No table, column or row is dropped.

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
- No data, table or feature is deleted without the owner's decision.

## 2. The four objects

In the code and the log, a folder is a `space` and a data table is a `base`.

| Object | What it is | Existing event kinds | New event kinds | Current tables |
|---|---|---|---|---|
| Folder | A node of the tree. It is a bot: settings, job profiles, forms, state panel | `space_created`, `space_labeled`, `space_retired`, `alias_defined`, `dashboard_imported` | `folder_configured`, `form_saved`, `form_retired` | `bots`, `bot_settings` |
| Note | A fact or a law, inherited down the tree. Files are attached to it. Tables are its structured form | `note_created`, `note_updated`, `note_retracted`, `note_confirmed`, `file_stored`, `file_retired`, `base_created`, `base_imported`, `rows_added`, `row_superseded`, `row_retired`, `base_dropped` | none | none, replayed from the log |
| Task | One list per folder (#334) | none | `task_saved`, `task_commented` (#386) | `cards`, `ticket_meta`, `card_comments`, `card_deps` |
| Exchange | Chat messages, delegations, runs, approvals, widget answers | none | `message_posted`, `run_changed`, `approval_decided`, `widget_answered` (#387) | `bot_messages`, `bot_runs`, settled widgets of `bot_audit` |

`key_created`, `key_revoked` and `key_rotated` are access events. They belong to
none of the four objects and are kept.

The new kinds listed here are the only ones decided. Until the release that
tolerates unknown kinds is in service, the new core writes existing kinds only.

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
  not in the log. Old todo-tagged notes become tasks: the note and its history
  are kept, it only leaves the memory view. A pinned roadmap note that automation
  reads stays where it is, as do notes named by an alias and notes holding instructions or rules
  (`todo-tasks`, [command line](../cli.md)).
- **Delegation.** The top bot is the bot of the root folder. It hands work over
  with `ask`; the server routes it, the reply comes back as a message, and the
  current depth limit of 4 stays. A mention is an `ask`.
- **Exchanges (#387).** Kept in the log: messages, decisions (approvals, widget
  answers) and run results (outcome, usage). Disposable: traces (token streams,
  tool call arguments and results). Messages are read from their tables and are
  not loaded into the in-memory state. A widget posted in the chat is part of its
  message.
- **Message texts stay outside the log.** An exchange event holds identifiers and,
  for each text (message, its attached events, run error), a SHA-256 fingerprint
  salted with a random value per row. The text stays in the chat tables and the
  salt in `exchange_salts`; both can be removed, and the chain, which covers only
  what the log holds, still verifies. Without its salt a fingerprint cannot be matched
  against a guess, short texts included. Nothing is removed by default, and no
  button or command removes anything today. Limits: backups, exports and copies
  made before a removal keep the text and the salt, and so do the traces and the
  database pages and search index until they are rewritten.
- **Write order and rollback.** One transaction appends the event and updates the
  current tables. While the current release is a rollback target, the task and
  exchange commands keep those tables up to date, so nothing written by the new
  core disappears when going back. Once these commands ship, every write to those
  tables goes through them, current pages included. A `reconcile` command compares
  log and tables by content, not only presence: every field of every task,
  comment, message, run and decision (texts of the chat through their
  fingerprints). It lists each difference. After a rollback, when old
  code wrote a table without an event, it appends an event carrying the current
  value of the row. A row found only in the log is reported, never removed.
- **Imports.** The payload of an import event carries the source table and row id
  (unique, so the import can be replayed), the original author and the original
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

**Folder state panel:** a declared list of blocks, inherited: tasks by state, bots
at work (only proven runs), latest activity, figures from tables, checks of a
linked repository. It takes over the role of dashboards (#379).

Dashboards and mini apps stay in place, unchanged, until the owner decides. The
new forms and panel are built beside them:

| Existing | What is built beside it |
|---|---|
| Dashboard manifests (`*.dashboard.json` and imported ones) | Panel blocks. Manifests are already declarative and computed by the server, so that computation is reused. Board blocks map to the task view, input blocks to forms |
| HTML mini apps (`*.app.html`) | One form per input and panel blocks for the figures, written one by one. Custom drawings have no equivalent |
| Mini app host (`/apps/<name>`, isolated frame) | Nothing to build; it stays |

## 4. One command list

A single registry in Rust (today's `commands::COMMANDS`, extended to everything)
declares for each command: name, input and output schema, audience (app,
assistant, bot, ingest, runner), and whether it reads or destroys. It generates
the HTTP API (`POST /api/v1/<command>`, `GET /api/v1/events` for live updates),
the MCP tool list (HTTP and STDIO) and the command line. Perimeter, approval and
journal are applied once, in the registry. Handlers hold no transport code.

The list below is a proposal. #381 marks which write tools are in use, and that
settles their aliases.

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
| Apple Health register, only where granted: `health_entry_add`, `health_entry_list`, `health_entry_cancel`, `health_entry_state` ([health-entries.md](../health-entries.md)) | same names, same rights |

Not in the new list, but still answered as today:

- **App and command line:** `keys_list`, `storage_list`, `import_status`,
  `anomalies`.
- **Cleanup and one-off migration:** `janitor_status`, `janitor_run`,
  `janitor_review`, `review`, `health_ingest_notes`.
- **Voice:** `voice_tasks`, `voice_task`, `voice_upload_start`, `voice_settings`.

Health keys keep their current tool list, unchanged.

Old names keep being answered but are no longer listed (the server already does
this for five older names, `SUPERSEDED` in `crates/server/src/mcp.rs`). No name
stops being answered in this plan. Calls are counted by name, so a later decision
rests on figures.

**Frozen contract for external writers**, never changed without the writer's
own update:

- `/mcp` over Streamable HTTP, `Authorization: Bearer`, current keys, scopes and
  folder grants, both current public addresses.
- `health_ingest`, `health_status`, `health_statuses`, `health_symptoms`,
  `health_targets`, `health_raw_put`, `file_put`, `base_list`, `base_rows`,
  `base_add`, `base_update`, `base_retire`, `remember`, `supersede`.
- Replay safety, including the `X-Arcula-Queue-Id` header.
- The `initialize` handshake of revision 2025-06-18. The latest MCP revision,
  2026-07-28,
  [removes it, with sessions](https://modelcontextprotocol.io/specification/2026-07-28/changelog),
  and lets a server
  [serve both generations](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning).
  The server must do both.
- The contract tests of #381 run against every candidate build.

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

No table is dropped. **Idle** means: no longer written once its replacement
ships, and kept.

| Tables | Fate |
|---|---|
| `events` | **Keep.** The truth |
| `accounts`, `identities`, `api_keys`, `sessions`, `recovery_codes`, `invites`, `onboarding_windows`, `oauth_clients`, `oauth_codes`, `oauth_tokens` | **Keep.** Sign-in and access, outside the log |
| `settings`, `schema_version` | **Keep.** Folder-level settings (write rules, folder names) are read as Folder settings |
| `anomalies`, `anomaly_tips` | **Keep.** Journal of refused calls |
| `sqlite_sequence` | SQLite internal |
| `bots`, `bot_settings` | **Folder** settings |
| `bot_todo_source`, `card_boards`, `autonomy_folders`, `autonomy_modes`, `autonomy_control`, `autonomy_triggers` | Merge into **Folder** settings (source, mode, on/off, pause, schedule); idle |
| `mcp_servers`, `mcp_secrets`, `mcp_tools`, `mcp_grants` | **Keep.** Plug-in tools of a folder |
| `cards`, `ticket_meta`, `card_comments`, `card_deps` | **Task**: imported into the log (#386), kept up to date |
| `card_claims` | **Keep.** Temporary leases |
| `card_history` | **Keep**, append only; still written while the current release is a rollback target |
| `autonomy_tickets`, `autonomy_goals` | Merge into **Task** (wait-until, failures, parent task); idle |
| `bot_messages`, `bot_runs` | **Exchange**: imported into the log (#387), kept up to date |
| `exchange_salts` | **Exchange**: salts of the text fingerprints, made with the first import |
| `bot_messages_fts`, `bot_messages_fts_data`, `bot_messages_fts_idx`, `bot_messages_fts_docsize`, `bot_messages_fts_config` | **Keep.** Search index, rebuildable |
| `bot_audit`, `mcp_calls`, `autonomy_runs`, `autonomy_workers`, `autonomy_events`, `autonomy_journal`, `autonomy_ledger` | Traces and history of **Exchange**; not copied into the log, except the settled widgets of `bot_audit` (the decisions); idle |
| `autonomy_limits`, `autonomy_pools`, `autonomy_pool_flags` | Replaced by one inherited spending cap per folder; idle |
| `autonomy_rates`, `autonomy_quota`, `autonomy_harness_state`, `bot_providers` | **Runner** configuration and state; idle |
| `bots_schema_version` | **Keep** |
| `providers`, `proposals` | **Keep.** Cleanup assistant |
| `voice_tasks`, `voice_settings`, `voice_keys` | **Keep.** Voice stays, outside the core |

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
| Daily journal page | Keep (note, a view by date) |
| Cards, board, repeats, tasks table, todo notes | Merge into task |
| Laws and write rules | Merge into note (laws) and folder (rules) |
| Dashboards, mini apps | Stay in place; forms and panel added beside (§3) |
| Server-rendered pages (`site.rs` and friends) and the bots web app | One new web app beside them, mobile first, installable, with [Web Push](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/). Pages serving health, dashboards, tables, mini apps and voice stay |
| Sign-in, passkeys, two-factor, keys, OAuth, invitations | Keep |
| Encryption, backups, export, import, Markdown projection | Keep |
| Code map, connections graph, cleanup assistant, bot terminal | Stay in place, outside the new core; the owner decides later |
| Engine installer and sign-in pages, sandbox, STDIO bot memory | Replaced by the runner (#379) |
| Autonomy engine | Its queue merges into tasks; schedule, caps and pause stay in the server |
| Watchdog, rate limit, front buffer, replay protection | Keep; operations, not product |
| Voice and transcription endpoint | Stays in place, outside the core and the new tool list |

## 7. Migration

Each step ends on its check. Database changes are **additive only**.

| Step | Content | Done when | Rollback |
|---|---|---|---|
| 1 | This record. Freeze of new features | Record accepted | none needed |
| 2 | Memory core and API: #380 to #386, then #387; new API beside the current one | The "done when" of each ticket (zero difference on a copy, contract tests, rollback rehearsal, one task per card). After deployment: `reconcile` reports no difference in content, rows from the external app arrive the next day, a restore drill passes | Before the first new event kind: the current release. After: the release that tolerates unknown kinds (#384) |
| 3 | New web app at a separate address. First screen: the single task list and the inherited laws of a folder; then chat, memory, phone, notifications | The owner does daily work in that folder for 7 days without the current app (proposed duration) | The current app stays the default |
| 4 | Runner on one pilot folder | A task yields a branch or file that survives a restart; a bot asks with a widget and uses the answer; takeover works from a phone; from inside a desk, the data folder, the host, the local network and an unrelated folder are all refused | Turn the runner off for the folder; current chat code is still there |
| 5 | Switch folder by folder; forms and panels beside dashboards and mini apps | Every folder switched; no call to a replaced page for 30 days | Switch the folder back |
| 6 | With the owner's go, retire only what #379 lists: old pages that the new app duplicates, duplicate task paths, engine installers, home-made sandbox | Contract and comparison tests pass without them; backup restore verified again | Keep the last release with that code, built with the tolerant reader |

**Pilot.** First a new folder with a throwaway repository, then one real folder
with code, no health, money or client data, where a failure costs nothing.

## 8. Questions for the owner

Working answers, cautious and open to change by the owner. Only the first was
needed before #387.

1. **Can a bot conversation be erased?** It must stay possible. The texts are
   therefore kept outside the log (§2). Nothing is erased by default and there is
   no erase button or command yet.
2. **May a page that draws things forms and charts cannot be switched off once it
   has a replacement?** No: such a page stays.
3. **Which real folder should the first bot work in?** Deferred with the bot work
   (step 4). Until then no bot reads a real folder.

## Sources

Official project and vendor documentation, and protocol specifications, read on
2026-12-31; linked where used. The DevTools and `podman run` pages were checked
through a documentation index. The statements about the current system come from
the source at `43bef28` and from the schema and row counts of the live database
(read only; no content read). Durations (7 and 30 days) and the tool counts of the
new list are design choices, not measurements.
