# Architecture

## One truth: the log

Every write becomes an immutable event in a log (the `events` table).
An event carries: account, space, type, date, author, content, and the hash
of the previous event. All memory is rebuilt by replaying the log.

Materialized state (notes, versions, statuses) is computed from the log and
never modified by hand. Statuses are: active, superseded, retired, confirmed state. A retirement deletes nothing: it changes the status and adds a version.

## Storages are projections

A storage (SQLite, Markdown folder) does not hold the truth.
It receives the state and reflects it. A change made in a storage (editing
in Obsidian) first becomes an event, then propagates.
On conflict, the last write wins and the old version stays in the
history: never two truths. Google Drive is a planned storage, not available yet (see the [roadmap](ROADMAP.md)).

## Access

A single service core serves the three entry points:

- `/mcp` over HTTP (Streamable HTTP, API key `Authorization: Bearer`);
- `scribe mcp` over STDIO (same state, same database, no second server);
- the local site (onboarding, reading, search) - later milestones.

## Code

- `crates/core`: log, state, accounts and keys. No dependency on the system.
- `crates/server`: HTTP and STDIO transports, per-OS paths, commands.

- `bots` (optional): per-space bots, behind the `bots` cargo feature of both
  crates (`cargo build -p arcula-server --features bots`). Storage lives in
  `crates/core/src/bots`, configuration and routes in `crates/server/src/bots`.
  Without the feature nothing is compiled and nothing changes; with it, the
  module stays inactive until `ARCULA_BOTS=1`. See
  [ADR 0001](adr/0001-bots-module.md).

The core knows neither Linux nor systemd: system integration lives in
`src/service.rs` and in the installation scripts.
