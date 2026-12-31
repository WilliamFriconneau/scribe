# ADR 0001: Bots module

- Status: accepted
- Tracking issue: #236
- Related tickets: #201, #202, #203, #237

## Context

Scribe bots give each space an assistant that works on that space and its
descendants. A throwaway prototype validated the shape (Axum, SQLite, a
pseudo-terminal, xterm.js). Several choices were still implicit. This record
fixes them so that each later ticket can cite a decision.

## Decisions

### 1. The bots are a module of this repository

Bots live in the existing workspace as a module, behind a cargo feature
named `bots`. They are not a new product and not a separate service.

- Storage code sits in `crates/core`, next to the cards, because the tables
  live in the account database and follow its backup and encryption.
- Configuration and HTTP code sit in `crates/server`, next to the other
  routes, and share its accounts, keys and sessions.
- A new crate is not created now. It can be extracted later if the module
  needs a different release rhythm; the feature boundary keeps that cheap.
- With the feature off, the build and the behavior are unchanged.

### 2. Storage: the account database

Bot data (messages, runs, settings) is stored in the account database, in
tables that the journal ignores, as the cards are. A bot is identified by
`(account, space)`. Spaces are a projection of the journal and have no table,
so no foreign key can point at them; the bot module checks the link instead.
The schema is versioned on its own, idempotent and reversible.

### 3. One bot per space, mandatory

Every space has exactly one bot (1:1). The bot is created with the space and
retired with it. A space without a bot is an error state to repair, not a
supported configuration.
Declaring a retired space again brings the same bot back, with its history.

### 4. Inheritance along the branch

A bot inherits instructions, rules, todo and settings from its ancestors.
Resolution walks the parent chain of the space. A descendant can narrow what
it inherits (tools, skills, perimeter) and cannot widen it. Amendment (#341):
memory reads and writes are allowed in the bot's own folder, its subtree and
its direct parent folder; siblings, grandparents and unrelated folders stay
refused. This is a fixed server rule, not a permission a child can widen
further.

### 5. Provider plugins are external processes

A provider (a model runtime or a command line agent) is a separate process
that speaks a normalized event stream with the server. The server does not
link provider code. A deterministic demo provider is kept for tests and
offline use.

### 6. Native tickets

Work items use the existing cards, extended where needed. No separate ticket
store is introduced, and no external tracker is required.

### 7. PWA only

The user interface is a web application served by the server. There is no
native client for bots.

### 8. Local deployment is a first-class profile

The server must run on a single device with local storage, without a reverse
proxy, an identity provider or network access other than the chosen
providers (#237). Authentication sits behind one interface with a local
single-user mode and a hosted mode. Nothing in the module may hard-depend on a
hosted identity provider.

### 9. Satellites use the public API

A satellite application (audio capture, for example) lives in its own
repository. It talks to the server only through its public HTTP API and
MCP, with memory adapters. It is out of scope for the module.

## Out of scope

- A native application for bots.
- Audio capture applications (satellites, see decision 9).
- External terminal multiplexers.

## Consequences

- Later tickets build inside the `bots` feature and add no dependency to the
  default build.
- Schema changes are made through the module's own versioned migration.
- The perimeter, secrets and terminal tickets are required before the module
  is exposed beyond a single trusted user.
