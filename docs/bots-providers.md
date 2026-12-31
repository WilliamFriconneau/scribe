# Bots: agent CLI providers and the provider registry

Status: part of the `bots` feature. Tickets: pi #211, Claude Code #210, provider
configuration #264 (backend only), contract tests and version probe #256, no
memory outside Scribe #266. Code: `crates/server/src/bots/provider/cli/`,
`provider_config.rs`, `provider_routes.rs`, `crates/core/src/bots/providers.rs`.
Tests: `crates/server/tests/bots_cli_providers.rs`,
`bots_provider_routes.rs` and the unit tests next to the code.

This branch is stacked on the STDIO memory branch (#263, #266): it merges
`feat/263-stdio-memory` (see `docs/bots-memory.md`) and uses its interface.

The harness manager (install, accounts, models, folders, wizard) and the OpenCode plugin are in
`docs/bots-harnesses.md`.

## What exists

- Two providers that drive a command line agent: the pi coding agent over its
  RPC mode, and Claude Code over its streaming JSON mode. Both implement the
  `Provider` trait and produce the normalized events of
  `docs/bots-provider-protocol.md`.
- A provider registry in the account database (`bot_providers`, schema
  version 4) and an API under `/api/bots/v1/providers`.
- A provider `test` that starts a throwaway session in the sandbox.

## Design

The CLIs already speak a line protocol, so there is no adapter program between
them and the server: `provider::cli::runner::CliProvider` starts the CLI as the
supervised child process (the same limits, restart policy, process records and
orphan reaping as `provider::plugin`) and a per-CLI `Dialect` turns its lines
into events. This is a deliberate difference from ADR 0001 decision 5, which
asks for provider code in separate processes: the CLI is the separate process;
only the translation of its output lives in the server. The translation is pure
and is replayed against transcripts in unit tests.

- **Sandbox (#254).** Every start goes through `Confinement`; a provider that
  the sandbox gate refuses cannot be built. The policy
  (`recommended_policy`) turns the write guard of #266 on explicitly, allows TCP
  port 443 and name resolution only, and sets limits that leave room for a
  JavaScript runtime. No proxy variable is passed: the environment is the
  allow-list of the sandbox plus the fixed variables of the dialect.
- **Layout under the write guard.** The workspace root is read only; the agent
  writes `work/` and `tmp/`. A session gets `work/<uuid>/` (working directory,
  kept) and `tmp/scribe-session-<uuid>/{config,home,tmp,xdg}` (removed when the
  session closes, with every transcript the CLI wrote). The config directory of
  the CLI (`PI_CODING_AGENT_DIR`, `CLAUDE_CONFIG_DIR`), `HOME`, `TMPDIR` and the
  XDG variables point there. The scanner watches home for native memory files;
  package and toolchain caches (`.cargo`, `.rustup`, `.npm`, #370) are ignored
  because ordinary build work downloads them there, and the directory is
  removed when the session closes.
- **Credentials.** The registry holds a relative pointer (`credential_ref`) to
  a directory (or file) under the provider home (`ARCULA_BOTS_PROVIDERS_HOME`,
  for example `/var/lib/arcula/providers/`), owned by the server user and not
  granted to the sandbox. At session start the server copies the CLI's
  credential files into the session config directory; at the end it copies a
  refreshed token file back after checking that it is a JSON object of at most
  1 MiB (an agent cannot damage the stored credentials by writing garbage to its
  copy). Symbolic links are never followed. The copy inside the workspace is
  readable by the agent while the session runs: a CLI that holds a credential
  hands it to the process that uses it, and the sandbox only bounds where it can
  be sent (port 443, see `docs/bots-sandbox.md`, "What the sandbox does not
  protect").
- **Memory (#263, #266).** A `MemoryBinding` on the provider settings makes
  each session start one `MemorySession` outside the sandbox; its neutral
  `McpStdioEntry` is rendered in each CLI's own MCP file (below), the relay
  executable is added to the read-only grants, and the session is dropped at the
  end. Each dialect declares how the CLI's own memory is switched off
  (`NativeMemory`); `check_declaration(.., true)` runs before every start and
  the launcher built by the registry has `require_native_memory_declaration()`,
  so a provider that cannot say is refused. A `RunGuard` snapshot is taken at
  the start; at the end of every turn the scanner runs before the terminal event
  is delivered, and a finding (`memory_outside_scribe`) replaces it with a normal
  `error` event (`code: provider`, `retryable: false`); the process is then
  stopped, the files are quarantined and the finding is journaled.
- **Events.** `delta`, `tool_call`, `tool_result`, `usage`, `done`, `error` as
  in the protocol. Tool results and tool inputs are cut at 16 KiB and 32 KiB so
  that one big file cannot end a turn with a `limit` error. A tool whose name
  starts with `ticket_` is renamed `cli_ticket_<...>`, so that an agent tool of
  that name can never make the server run a ticket operation a second time. A
  call to the tool `scribe_widget` (bare, or as `mcp__<server>__scribe_widget`)
  becomes a `widget` event and its result is not shown; there is no other path
  from an agent to a widget. The memory server of #263 does not offer that tool
  yet: the mapping is ready and waits for the widget layer (#241) to provide it.
- **Cancellation.** pi: the `abort` command; Claude Code: the `interrupt`
  control request. The process is kept when it answers within `cancel_grace`
  (the next turn reuses it); otherwise it is killed and the turn ends with
  `done` / `cancelled` anyway.
- **Restart.** A stopped process is started again by the next `send`, with the
  failure window of the plugin policy. The conversation continues
  (`--session-id` for pi, `--resume` for Claude Code), because the session
  directory outlives the process.
- **Usage and cost.** `usage` events carry token increments. Cost comes from
  the CLI (`usage.cost.total` of pi, `total_cost_usd` of Claude Code, which is
  cumulative and is turned into steps). The session budget is passed to Claude
  Code as `--max-budget-usd` (what is left at each start) and enforced by the
  provider for pi, which has no such flag: past the cap the turn is aborted and
  ends with `error` / `limit`, message `over_budget: ...`. Costs are estimates of
  the CLI, not a bill.
- **Version probe (#256).** The first start runs `--version` in the sandbox,
  parses it, and applies the policy: older than the minimum is refused, newer
  than the last tested version warns and starts (`refuse_newer` refuses, `pin`
  allows one exact version). Tested versions: pi 1.10.0 (minimum 1.10.0),
  Claude Code 2.1.322 (minimum 2.1.259, the first with `--permission-prompts`).
- **Request options.** `SessionRequest.options` may carry `tools` (allow-list),
  `effort` and `budget_usd`; a request can lower the budget, never raise it.

## pi

Sources, all read on 2026-12-29 (level: documentation of the vendor, MIT
licensed repository `earendil-works/pi`, tag v1.10.0; not peer reviewed):
`packages/coding-agent/docs/` — `rpc.md`, `rpc-commands.md`, `json.md`,
`message-types.md`, `cli.md`, `mcp.md`, `providers.md`, `configuration.md`,
`environment-variables.md`, `security.md`, `sessions.md`, `models.md`
(<https://github.com/earendil-works/pi/tree/main/packages/coding-agent/docs>).
Checked on the installed 1.10.0 package: `--version`, `--help`, `--list-models`
and a `get_state` round trip (recorded as `pi-1.10.0-get_state.jsonl`).

| Need | What is used |
|---|---|
| Mode | `pi --mode rpc`: JSON commands on stdin, responses and session events on stdout, strict LF framing, diagnostics on stderr |
| Prompt, cancel | `{"type":"prompt","message":...}`, `{"type":"abort"}`; `prompt` is answered once accepted, then events stream until `agent_settled` |
| End of turn | `agent_settled` (`aborted: true` becomes `cancelled`); a failed `prompt` response ends the turn with an error |
| Text | `message_update` with `assistantMessageEvent.type == "text_delta"` |
| Tools | `tool_execution_start` / `tool_execution_end` (`toolCallId`, `toolName`, `args`, `result.content[].text`, `isError`) |
| Usage and cost | `message_end` of the assistant message: `usage.{input,output,cacheRead}` and `usage.cost.total` |
| Model | `--model provider/id`; the start-up `get_state` answer must report that model, otherwise the start fails with `model_unavailable` |
| Thinking level | `--thinking off\|minimal\|low\|medium\|high\|xhigh\|max` |
| Credentials | `<agent-dir>/auth.json`; `--agent-dir` and `PI_CODING_AGENT_DIR` select the directory. Provider id for OpenCode Go: `opencode-go` (env var `OPENCODE_API_KEY` exists but is not used: a secret in the environment is exactly what this design avoids) |
| MCP | `<agent-dir>/mcp.json` in the usual `mcpServers` format, loaded by the built-in extension: `--no-extensions -e builtin:mcp`; `--no-mcp` when there is no server |
| Sessions | `--session-dir <session config>/sessions` and `--session-id <uuid>` (opens or creates); removed with the session directory |
| Discovery off | `--no-context-files --no-skills --no-prompt-templates --no-themes --no-extensions --no-approve`; `--offline` and `PI_OFFLINE=1`, `PI_SKIP_VERSION_CHECK=1` |
| Tools | `--tools a,b` (replaces the default selection) |

pi documents no auto-memory feature. What it keeps (sessions, the agent
directory) is redirected into the session directory that is deleted at the end,
and the loading of `AGENTS.md` / `CLAUDE.md`, skills, prompt templates and
extensions is switched off. The declaration says exactly that.

Install provenance of the version used for the tests: package
`@earendil-works/pi-coding-agent` 1.10.0, published 2026-12-11 (18 days before
the check, the newest release at least two weeks old; 1.11.0 and 1.12.0 are
newer), repository `earendil-works/pi`, npm SLSA provenance attestation
present, `npm audit signatures`: 121 packages with verified registry signatures,
44 with verified attestations. One dependency (`protobufjs`) declares an
install script; the tests used `npm install --ignore-scripts`. The installation
was made in a throwaway directory.

## Claude Code

Sources, read on 2026-12-29 (level: documentation of the vendor):
<https://code.claude.com/docs/en/headless>, `/memory`,
`/agent-sdk/agent-loop`, `/agent-sdk/streaming-output`, `/agent-sdk/typescript`
(partly read); `claude --help` and `claude auth login --help` of the installed
2.1.322; and a search of the 2.1.322 binary for the names that matter
(`CLAUDE_CODE_DISABLE_AUTO_MEMORY`, `autoMemoryEnabled`, `claudeMdExcludes`,
`CLAUDE_CONFIG_DIR`, `--permission-prompts`, `--strict-mcp-config`,
`--append-system-prompt-file`, the `interrupt` control request,
`.credentials.json` in the configuration directory). The terms of use of
driving the CLI from a server are a decision of the owner (#210): not a blocker.

| Need | What is used |
|---|---|
| Mode | `claude -p --input-format stream-json --output-format stream-json --verbose --include-partial-messages`; one process per session, one `result` message per user message |
| Input | `{"type":"user","message":{"role":"user","content":...}}` per line |
| Text | `stream_event` / `content_block_delta` / `text_delta`; the text of a message that was not streamed is taken from the `assistant` message |
| Tools | `tool_use` blocks of `assistant` messages, `tool_result` blocks of `user` messages; messages with a `parent_tool_use_id` (subagents) are not forwarded |
| Usage | the usage of each assistant message (last value per message id), summed at the `result`; cost from `total_cost_usd` (cumulative) |
| End of turn | `result`: `success` is `done`; `is_error` with `success` is an error (the text decides `unauthenticated`); `error_max_budget_usd` is `error` / `limit` `over_budget`; `error_max_turns` is `done` / `limit`; other subtypes are provider errors; a `result` without `subtype` is a protocol error |
| Cancel | `{"type":"control_request","request_id":...,"request":{"subtype":"interrupt"}}` |
| Permissions | `--permission-mode dontAsk --permission-prompts none` (nobody answers: what is not allowed is denied); `--tools` restricts the built-ins, `--allowedTools` pre-approves rules and the memory server (`mcp__scribe`); the default is read only (`Read,Glob,Grep`) |
| MCP | `--strict-mcp-config --mcp-config <config>/mcp.json` (`mcpServers`, `type: stdio`) |
| Settings | `--setting-sources user`, with the session's own `settings.json`: `autoMemoryEnabled: false`, `claudeMdExcludes` for `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `.claude/rules` |
| Memory off | `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` and the settings above; `--disable-slash-commands` |
| Other switches | `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`, `DISABLE_TELEMETRY`, `DISABLE_AUTOUPDATER`, `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS` = 1 |
| Model, effort, cap | `--model`, `--effort low\|medium\|high\|xhigh\|max`, `--max-budget-usd` |
| Credentials | `$CLAUDE_CONFIG_DIR/.credentials.json` (the subscription login) and `.claude.json`; only the first may be refreshed and copied back |
| Conversation | `--session-id <uuid>` at the first start, `--resume <uuid>` after a restart |

`--bare` is not used: Claude Code documents that it never reads the
subscription login (OAuth and keychain are ignored).

## Registry and API

Table `bot_providers` (schema version 4, additive and idempotent, dropped by
`migrate_down`): `id`, `kind` (`pi`, `claude`, `demo`), `label`, `executable`
(absolute path), `version_policy` (`warn`, `refuse_newer`, `pin`) and
`version_pin`, `credential_ref`, `default_model`, `effort`, `budget_usd`
(per session), `enabled`, `options` (JSON: `tools`, `read_only`), timestamps.
There is no column for a secret and no field of the API accepts one: unknown
fields are refused, and a value that looks like a secret (`sk-`, `eyJ`, `ghp_`,
...) is refused in every text field. Per-branch assignment stays in the bot
settings (`bot_settings.provider`, #214); a provider that a bot uses is not
deleted.

| Route | |
|---|---|
| `GET /api/bots/v1/providers` | the providers of the account and the known kinds (program, minimum and tested version, efforts); `credentials_present` says whether the credential file exists, its content is never read |
| `POST /api/bots/v1/providers` | create (`201`; `409` if the id exists; `422` with the field when a value is refused) |
| `GET`, `PATCH`, `DELETE /api/bots/v1/providers/{id}` | read, change the fields that are present (`id` and `kind` cannot change), delete (`409 in_use` lists the spaces) |
| `POST /api/bots/v1/providers/{id}/test` | body `{"prompt": "..."}` optional; starts a throwaway session in the sandbox with no tool and a budget of at most 0.25 US dollar, and answers `200` with `{"ok":true,"report":{version, version_status, model, input_tokens, output_tokens, cached_input_tokens, cost_usd, reply_chars, elapsed_ms}}` or `{"ok":false,"error":{"code","message"}}` |

Test error codes: `credential_missing`, `unauthenticated`, `over_budget`,
`sandbox_unavailable`, `version_refused`, `model_unavailable`,
`executable_unavailable`, `native_memory`, `timeout`, `provider_error`. The
routes are behind the same guard as the other bots routes (session or local
token, origin check, CSRF token for changes). At most two tests run at once
(`429 busy`). Changes are logged (`tracing`, no secret); a journal row in
`bot_audit` needs a bot and is left to the UI ticket.

Environment: `ARCULA_BOTS_PROVIDERS_HOME` (absolute path of the provider home;
without it `test` answers `503 providers_home_unset`), `ARCULA_BOTS_WORKSPACE_ROOT`
(where the workspaces of tests are made; default under the temporary
directory), and the existing `ARCULA_BOTS_ALLOW_UNCONFINED`.

## Connecting the two providers (owner steps)

Everything below is done once by the owner as the server user, outside this
repository. Nothing here is automated, on purpose.

1. Install the programs outside the sandbox grants' reach but readable by it
   (for example `/opt/pi` for pi 1.10.0 with `npm install --prefix /opt/pi
   --ignore-scripts @earendil-works/pi-coding-agent@1.10.0`, and the Claude Code
   binary). Use absolute paths in the registry.
2. Create the provider home (`/var/lib/arcula/providers/`, mode 0700, owned by
   the server user) and set `ARCULA_BOTS_PROVIDERS_HOME`.
3. pi with OpenCode Go: put the pi `auth.json` of the owner in
   `<home>/pi-go/auth.json` (the file that `pi auth login opencode-go --api-key`
   writes into its agent directory; run it with `--agent-dir <home>/pi-go` to
   create it there). The `opencode-go` entry must be in it.
4. Claude Code with the subscription: log in once, interactively, into a
   dedicated configuration directory: `CLAUDE_CONFIG_DIR=<home>/claude-main claude auth login`
   (browser flow; this step cannot be automated). It writes
   `.credentials.json` there.
5. Register the two providers (`POST /api/bots/v1/providers`), for example
   `{"id":"pi-go","kind":"pi","executable":"/opt/pi/node_modules/.bin/pi",
   "credential_ref":"pi-go","default_model":"opencode-go/deepseek-v4.1-flash",
   "effort":"low","budget_usd":1}` and `{"id":"claude-main","kind":"claude",
   "executable":"<absolute path of the claude binary>","credential_ref":"claude-main",
   "default_model":"sonnet","effort":"medium","budget_usd":5}`, then call
   `.../test` on each.

## What is not verified

- No model call was made. The transcripts of turns (`pi-1.10.0-*`,
  `claude-2.1.322-*` except `get_state`) are written from the documentation,
  not recorded (`fixtures/PROVENANCE.txt`). The first real turn can reveal a
  field that the documentation does not show: the parsers fail loudly (`protocol`
  error) instead of guessing.
- Real programs were only started under the guarded sandbox with placeholder
  credentials: pi 1.10.0 (`--version` and the `get_state` handshake, model
  resolved, nothing written outside the session directory) and Claude Code
  2.1.322 (`--version`, and a turn that ends with "Not logged in" without any
  API call, mapped to `unauthenticated`). A logged-in Claude Code turn, a pi
  prompt, tool use under the guard and the OAuth token refresh and copy-back
  have not been run.
- The `interrupt` control request of Claude Code and the shape of its `result`
  after an interrupt are inferred from the SDK documentation and the binary,
  not observed. If it is not honored the process is killed after `cancel_grace`
  and restarted with `--resume`.
- Usage of Claude Code is summed from assistant messages; `result.usage` may
  differ for turns with subagents (their messages are not forwarded).
- The scanner walks the workspace after each turn: large work trees make turns
  slower, and a note kept under an unrelated name is not detected (limits of
  `docs/bots-memory.md`).
- The credential copy is readable by the agent while a session runs (see
  above); the port-443 egress limit of the sandbox applies.
- The memory entry is wired through `MemoryBinding`; nothing in the server
  builds a binding for a chat yet (that belongs to the chat and settings
  tickets: the registry and `ProvidersRuntime::build` are ready for it).
- The UI, the CLI equivalents (`scribe bots provider ...`), per-branch
  inheritance previews and the journal rows of #264 are not part of this change.
