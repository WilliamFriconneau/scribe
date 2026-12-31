# Bots: the harness manager

Status: part of the `bots` feature. Tickets: provider configuration #264, Claude Code #210,
pi #211, OpenCode #212, sandbox #254. Code: `crates/server/src/bots/harness/`, the page in
`crates/server/assets/bots/harnesses.html` and `js/harness/`, the texts in
`crates/server/src/i18n_harness.rs`. Tests: `crates/server/tests/bots_harness.rs`, the unit tests
next to the code, and `scripts/e2e/harness.mjs` (browser).

Vocabulary: a **harness** is the program that runs an agent (pi, OpenCode, Claude Code, Codex,
the demo one). An **account** is access to models (an OpenCode Go key, a Claude subscription
sign-in, an API key). A folder (a bot) is bound to a harness, a model, an account and an effort,
and inherits what it does not set from its parent folder.

## What the owner can do

The Harnesses section is reachable from the Connections page ("Add source", then "Harnesses and
accounts"), from the workspace header, and at `/harnesses`. On an instance with no harness it
opens on a five step wizard (pick, install, account, test, folder); afterwards it has three tabs:

1. **Harnesses**: one card per known harness with its status, the exact versions on offer, install,
   update notice, rollback and removal of old versions, and a button that looks for programs that
   are already on the machine.
2. **Accounts**: the accounts of the signed-in person, and the forms to add one.
3. **Models and folders**: the ready-to-use setups (harness, account, model, effort) with a
   test button, and the folder tree with the setup each folder uses, own or inherited.

## Installing a harness

Sources, all official (read on 2026-12-30). Every pinned version is at least 14 days old, checked
in a test and again before each install (`min_age_days` of `assets/harness/known.json`).

| Harness | Package (npm registry) | Pinned | Source of the instructions |
|---|---|---|---|
| pi | `@earendil-works/pi-coding-agent` (MIT, repo `earendil-works/pi`) | 1.10.0 | the repository docs (`packages/coding-agent/docs/`) |
| OpenCode | `@opencode/cli` (MIT, repo `anomalyco/opencode`) | 2.5.1 | `opencode.ai/docs/cli/commands`, `cli/providers`, `cli/acp` |
| Claude Code | `@anthropic-ai/claude-code` | 2.1.322 | `code.claude.com/docs/en/setup`, `authentication` |
| Codex | `@openai/codex` (Apache-2.0, repo `openai/codex`) | 0.177.4 | `developers.openai.com/codex/auth` |

For each version the data is the integrity (`sha512-...`) of the root package as the registry
publishes it, the publication time, the size per platform and a **lock file** with the resolved
address and integrity of every package of the tree (`scripts/harness_pins.py` writes them with
`npm install --package-lock-only --ignore-scripts`; a person reviews the change). The pins above
are the versions the provider contract was tested against, except OpenCode and Codex, which have no
recorded transcript yet.

The installer is Rust code in the server; it starts no package manager and no install script:

1. **Plan** (`GET .../catalogue/{id}/plan`): the owner sees, before any click, the exact version,
   the publication date, the licence, the repository, the size, every package with its address and
   fingerprint, the destination and the steps in order. The plan has an id (a hash of what is
   shown); the install call must quote it, so what is confirmed is what is installed.
2. **Install** (`POST .../install`, `confirm: true`): one install per harness at a time, on a
   thread of the server. Each package is downloaded over HTTPS from `registry.npmjs.org` only (no
   redirect, any other host or scheme is refused), streamed to a file while its sha512 is
   computed, and compared with the lock before anything is unpacked. The tarball is unpacked
   by a reader that accepts regular files and directories under `package/` only (no links, no
   device files, no `..`, size limits). Files go to a staging folder and the folder is renamed
   into `<harness home>/<id>/<version>/` at the end, so an install is all or nothing.
3. **Probe**: the program is started once with `--version` in a clean environment. A program that
   does not start is not activated.
4. **Activate**: `<id>/current` is a symlink switched atomically; `state.json` keeps the previous
   version. The registry rows point at `current/...`, so a rollback needs no other change.
5. **Progress, logs, cancel**: `GET .../jobs/{id}` (stage, bytes, package n of m, the log of every
   address and command), `POST .../jobs/{id}/cancel`. A cancel leaves nothing behind.
6. **Rollback** (`POST .../rollback`) probes the previous version before switching. **Updates** are
   announced (a newer eligible version is in the catalogue) and never applied by themselves.

Because no program runs during the install, it is not started in the sandbox of #254; the sandbox
applies when the harness runs. The only program started by the manager is the harness itself, with
`--version`, `--list-models` / `models`, and the login command (below), each with a clean
environment, a throw-away home and a deadline. The network limit of the install is the host
allow-list above (the sandbox can only limit by port).

Requirements: Linux x86-64 or arm64, a folder the server user owns (`ARCULA_BOTS_HARNESS_HOME`,
default `<data dir>/bots/harnesses`), and Node.js 22.19 or newer on the `PATH` of the server user
for pi (the manager says so before the download). Programs already installed are detected by name
on the `PATH` and in a few folders of the server user; only `--version` is run, and the owner can
bind a detected copy (`source: "detected"`) instead of a managed one.

## Accounts

Stored under the provider home (`ARCULA_BOTS_PROVIDERS_HOME`, default `<data dir>/bots/providers`) in
`accounts/<scope>/<id>/` (mode 0700, owned by the server user; the scope is a hash of the Scribe
account, so accounts are isolated). The registry row only holds the relative `credential_ref`.

| Method | Harness | What happens |
|---|---|---|
| API key | pi, OpenCode | write-only form; written as `auth.json` with mode 0600. pi: `{"<provider>":{"type":"api_key","key":...}}` (pi `providers.md`). OpenCode: `opencode/auth.json` with `"type":"api"`, the legacy file that OpenCode's data directory import reads (see below) |
| Upload of a pi `auth.json` | pi | write-only; checked (JSON object of provider entries, 1 MiB at most) and refused if any value starts with `!`, because pi runs such a value as a command |
| Guided sign-in | Claude Code, Codex | the CLI's own login runs in a controlled child process; see below |

Secrets never come out: responses say that credentials are present and which provider names a file
covers (the top-level keys). They are not in logs, events, errors, the database or the account's
`meta.json`. Texts relayed from a CLI go through a scrubber. The credentials of an existing pi,
OpenCode or Claude Code installation, or of any other tool, are never read: the owner uploads the file.

**Guided sign-in.** Claude Code: `claude auth login` with `CLAUDE_CONFIG_DIR` set to the account
folder (documented: "Paste code here if prompted", `.credentials.json` under that directory).
Codex: `codex login --device-auth` with `CODEX_HOME` set to the account folder and a
`config.toml` saying `cli_auth_credentials_store = "file"` so that `auth.json` stays there. The
child has a clean environment, its own process group, `HOME` in a temporary folder and a 15 minute
limit. The manager picks the first `https://` address and a device code out of its output, shows
them, and for Claude Code takes the code the owner pastes back and writes it to the child's
standard input. The sign-in is "done" when the CLI exited successfully and the credential file
exists. The token is only ever in that file.

## Models, effort, presets

`GET .../models?harness=&account=`: pi (`pi --offline --list-models` with a copy of the account's
`auth.json` in a throw-away agent directory) and OpenCode (`opencode models`) list what the program
lists; Claude Code offers the documented aliases `sonnet`, `opus`, `haiku` (no listing command in
its documentation); Codex documents no listing command, so a name is typed. Efforts: pi
`off..max`, Claude Code `low..max`, OpenCode: the variants of the chosen model (a plain word).
Presets fill the form and name no account: pi with `opencode-go/deepseek-v4.1-flash` at `high`,
Claude Code `sonnet` at `high`.

## Binding and inheritance

`POST .../bind` creates or updates the registry row (`bot_providers`) for a harness and an
account (executable through `current/`, `credential_ref`, model, effort, and the read-only grant
of the harness folder for the sandbox). `PUT .../folders/{space}` sets provider, model and effort of
a folder (`bot_settings` of #214); an empty field is inherited from the nearest ancestor that sets
it, field by field, and `GET .../folders` shows the own and the effective value with where it
comes from. A setup that a folder uses cannot be deleted, nor the account of a setup.

## The test turn

The "Test the connection" button calls `POST /api/bots/v1/providers/{id}/test`: a real one-line
turn with no tool and a cap of 0.25 US dollar. It shows the model, the version, the tokens and the
estimated cost, or the failure in words: no credentials, not signed in or key refused, over the
cap, sandbox unavailable, version refused, model unavailable, program missing, timeout.

## The OpenCode plugin (#212)

`provider/cli/opencode.rs` drives `opencode acp` (Agent Client Protocol over standard input and
output, as documented on `cli/acp`). It follows the contract of pi and Claude Code: the same
`Dialect`, sandbox, credential staging, native memory declaration, version probe, normalized
events and budget handling. To fit a protocol with a session id, the runner got three small
hooks (`StreamParser::startup_next`, `prompt_line`, `cancel_line`, and `Parsed::Write` for the
answer to a request of the agent); the other dialects do not use them. Permission requests are
always declined.

## The Codex dialect (#393)

`provider/cli/codex.rs` drives `codex app-server` (JSON-RPC, one JSON message per line): one
process and one ephemeral thread per session. The session's `CODEX_HOME/config.toml` carries
the model, the effort, the instructions, the MCP servers, and turns off native memory,
instruction files, web search, connectors and sub-agents. A session reads only (no shell, edits
refused) unless the tool list of the branch names `Bash`, `Edit` or `Write`; then the sandbox of the
server is the only confinement. Approval requests are declined. Without a shell Codex cannot read
workspace files: a read-only bot works from its memory tools. The recorded turn comes from 0.180.0.

## What is not verified

- No model was called. No real install was run on the host; the real packages were only
  resolved (`npm install --package-lock-only`) and the tarball layouts listed, in a scratch folder.
- The OpenCode dialect follows the documentation of ACP and of OpenCode's `dev` branch; no
  OpenCode program was started. Whether version 2.5.1 has every flag and message, how the
  credentials import works on an empty data directory (the documentation says the legacy
  `auth.json` is imported during the database migration), and the shape of the usage fields are
  unchecked. The first real turn will show a `protocol` error rather than a wrong answer.
- Claude Code's and Codex's sign-in output was not observed: the address and code finders are
  generic.
- Codex runs through its dialect (below); no turn has been run through Scribe's sandbox with a
  signed-in account yet, and 0.177.4 was not started.
- Pinned binaries were not started here; `--version` and the probe were run on fake programs.
- The sandbox does not wrap the version probe, the model listing or the login child.
- A pi package needs Node.js; the manager checks the version on the server user's `PATH` only.
