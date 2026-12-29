# Bots: provider interface and plugin protocol

Status: version 1, part of the `bots` feature (#209). Code:
`crates/server/src/bots/provider/`.

A provider produces the assistant side of a conversation. The server talks to
every provider through the same traits and receives the same normalized event
stream. Providers that are separate programs (plugins) speak the line protocol
below.

## Interface

- `Provider`: `name()`, `redactor()`, `start_session(request)`.
- `Session`: `send(message)` returns a `Turn`; `cancel()`; `usage()`; `close()`.
- `Turn`: `next()` yields events until the stream ends; `cancel()`.
- Turns of a session run one at a time; a second `send` while a turn runs
  fails with `Busy`.
- A session request carries instructions, a model name and opaque options.
  It never carries secrets.
- `redactor()` is the redaction hook. Every text field of every event goes
  through it before it leaves the provider layer. The key vault (#215) will
  register its values there. A secret split across two separate `delta` events
  is not caught: keep secrets out of the provider's reach as well.

## Events

One JSON object per event, tagged by `type`, wrapped on the wire and in the
journal with the model version: `{"v":1,"type":"delta","text":"..."}`.
A reader refuses a version it does not know. Unknown extra fields are ignored.

| `type` | Fields | Notes |
|---|---|---|
| `delta` | `text` | Assistant text chunk. |
| `tool_call` | `id`, `name`, `input` | `id` unique in the turn. |
| `tool_result` | `id`, `content`, `is_error` | Follows the call with the same `id`. |
| `nested_agent_start` | `id`, `label`, `space?`, `provider?` | `id` unique in the turn. |
| `nested_agent_delta` | `id`, `text` | Only while the agent is open. |
| `nested_agent_end` | `id` | |
| `widget` | `id`, `kind`, `props`, `expires?` | Rich message of #241. The catalogue and the validation of `props` belong to the widget layer; this layer bounds the size. |
| `usage` | `input_tokens`, `output_tokens`, `cached_input_tokens?` | An increment, not a total. |
| `done` | `stop` | Terminal. `stop` is `end_turn`, `cancelled` or `limit`. |
| `error` | `code`, `message`, `retryable` | Terminal. `code` is `provider`, `unavailable`, `timeout`, `protocol` or `limit`. |

### Ticket tools (#216)

A provider reaches the tickets of its space only through typed `tool_call` events
whose `name` starts with `ticket_`. There is no other path: the provider holds no
database handle and no credential. The server runs the call for the bot of the
space the event comes from, with the same perimeter as the chat, and writes the
`tool_result` of the transcript itself (a `tool_result` the provider sends for the
same `id` is dropped). The perimeter is checked before the call is run (any `space`
in `input`) and again inside the transaction that reads the ticket, so a ticket of
another subtree answers `not_found`, journals `ticket_denied`, and is never changed.

| `name` | `input` (unknown fields are refused) |
|---|---|
| `ticket_list` | `space?`, `include_done?` |
| `ticket_create` | `title`, `body?`, `space?`, `parent?` |
| `ticket_get` | `ticket` |
| `ticket_comment` | `ticket`, `text`, `expected_version?` |
| `ticket_transition` | `ticket`, `state`, `expected_version`, `question?`, `waiting_on?`, `result?` |
| `ticket_claim` | `ticket`, `expected_version?` |
| `ticket_release` | `ticket`, `expected_version?` |

States, versions, the lease and the close guard are those of `docs/bots-api-draft.md`
(Tickets). The actor of the lease and of the journal is `bot:<space>`. The outcome
is shown in the transcript; handing it back to the provider in the same turn is not
part of this protocol yet (it is one-way), so a provider that needs a ticket id
reads it with a later `ticket_list`. Every call is journaled (`ticket_tool`,
`ticket_tool_refused`).

Rules, enforced by the turn guard for every provider:

- Exactly one terminal event (`done` or `error`), and it is the last event.
  If a provider stops without one, the server ends the turn with an
  `unavailable` error. Open nested agents are closed before the terminal event.
- Bounds (defaults): 16 KiB of text per delta (longer text is split, not
  dropped), 64 KiB per serialized event, 10 000 events and 4 MiB per turn, and a
  wall clock limit per turn. Breaking a bound ends the turn with a `limit`
  error.
- Widget answers from the user (`widget_action`) are produced by the server,
  not by providers, and are not part of the provider stream.

Limits on delegation and budgets (#251) and retention of the persisted journal
(#250) are separate tickets and are not enforced here.

## Plugin manifest

A plugin is a directory with `plugin.json`:

```json
{
  "name": "example",
  "protocol": 1,
  "command": "./run.sh",
  "args": ["--verbose"],
  "env": {"MODE": "fast"},
  "env_passthrough": ["PATH", "LANG"],
  "limits": {
    "start_timeout_ms": 10000, "idle_timeout_ms": 60000,
    "turn_timeout_ms": 600000, "write_timeout_ms": 5000,
    "cancel_grace_ms": 2000, "shutdown_grace_ms": 1000,
    "max_line_bytes": 131072, "max_input_bytes": 262144, "max_sessions": 8
  },
  "restart": {"max_restarts": 3, "window_ms": 60000, "backoff_ms": 200}
}
```

All fields except `name`, `protocol` and `command` are optional and show their
defaults above. Unknown fields are refused. A command with a `/` is resolved
against the plugin directory; a bare name is looked up on `PATH`.

Secrets are refused in manifests: arguments that look like a secret, and
environment names or values that look like one, make the manifest invalid. This
is a heuristic that catches mistakes; the rule is that secrets are injected into
tools by the key vault and never written in a manifest. The child starts with a
cleared environment: only the `env` entries and the `env_passthrough` names
(default `PATH`, `LANG`, `LC_ALL`, `TZ`) are set.

## Wire protocol

One process per session. UTF-8, one JSON object per line, `\n` terminated.
Standard error is discarded. Every message has `"v":1`.

Handshake:

1. Plugin writes `{"v":1,"type":"ready","protocol":1,"name":"example"}`.
2. Server writes `{"v":1,"op":"start","system":"...","model":null,"options":{}}`.
3. Plugin answers `{"v":1,"type":"started"}`, or `{"v":1,"type":"error","message":"..."}`
   to refuse. The whole handshake must finish within `start_timeout_ms`.

Server to plugin:

- `{"v":1,"op":"send","turn":"t1","text":"..."}`: start a turn.
- `{"v":1,"op":"cancel","turn":"t1"}`: stop the running turn.
- `{"v":1,"op":"close"}`: exit now.

Plugin to server, during a turn: events as above, each with the current
`"turn"` added: `{"v":1,"turn":"t1","type":"delta","text":"hi"}`. A message for
another turn is a protocol violation. After `cancel` the plugin should send
`{"type":"done","stop":"cancelled"}` within `cancel_grace_ms`.

## Misbehavior

Every case ends the turn with a terminal event and the plugin process is
stopped (a signal to its process group after a short grace period). The server
keeps running.

| Plugin does | Turn ends with |
|---|---|
| Silent for `idle_timeout_ms` | `error` / `timeout` (retryable) |
| Turn longer than `turn_timeout_ms` | `error` / `timeout` |
| Line longer than `max_line_bytes`, or an oversized event | `error` / `limit` |
| Not JSON, unknown type or version, wrong turn, bad order | `error` / `protocol` |
| Exits during the turn | `error` / `unavailable` (retryable) |
| Ignores `cancel` for `cancel_grace_ms` | `done` / `cancelled`, process killed |

Restart policy: a stopped plugin is started again by the next `send` of the
same session. Failures (start, crash, timeout, violation) are counted in a
sliding window shared by the plugin's sessions; each restart waits
`backoff_ms` times the failures in the window, and once there are more than
`max_restarts` failures in the window new starts are refused until it empties.
A turn that ends normally clears the count. `max_sessions` bounds the number of
processes alive at once. The session's instructions are sent again on restart;
conversation state beyond them is the plugin's business.

## Supervision

A process is identified by its pid and its start time (field 22 of
`/proc/<pid>/stat`), because pids are reused. The state of an identity is
`Alive`, `Dead` or `Unknown`. `Unknown` (the system could not answer, or the
platform has no `/proc`) is never treated as dead: nothing is signalled and no
record is deleted on a guess. A signal is sent only after the identity was
checked, and the identity is checked again before the forced one.

Each child is recorded in a record directory (pid, start time, plugin name, and
the identity of the server process that started it). At startup,
`reap_orphans` reads it and, for each record:

- owner still alive or unknown: left alone (another server uses the directory);
- child gone, or the pid now has another start time: record removed, nothing
  signalled;
- child alive: terminated, then killed after a grace period, record removed;
- child state unknown: record kept and reported.

Limits: on platforms without `/proc` the states are all `Unknown`, so reaping
does nothing. Signals are sent with the system `kill` command because the crate
forbids `unsafe`. Grandchildren that leave the plugin's process group are not
reached.

## Contract tests

`provider::contract` is a helper any provider can run:

```rust
let mut spec = ContractSpec::new("a prompt that gives a short turn");
spec.slow_prompt = Some("a prompt that streams for seconds".into());
assert_contract(&provider, &spec).await;
```

It checks stream rules and bounds, one terminal event, usage totals, sequential
turns, refusal of concurrent turns, cancellation (`done` / `cancelled` within a
deadline, session still usable), the redaction hook, and closing.
`tests/bots_provider_plugin.rs` runs it against a scripted plugin and checks
each misbehavior above.

## Demo provider

`provider::demo::DemoProvider` (#213) is a deterministic provider for tests and
offline demos. It is driven by JSON fixtures: a name, an optional `trigger`
word looked for in the user message (case insensitive), and steps (`text`,
`nested_agent`, `tool`, `widget`, `usage`, `wait`, `error`, `raw`). The first
matching fixture answers, otherwise the one named `default`. The built-in set
(`demo_fixtures.json`) has the triggers `nested`, `tools`, `widget`, `error`,
`slow` (100 chunks, 100 ms apart, for cancellation tests) and `leak` (text that
a redactor must mask). Fixtures are validated at load time with the same guard
as live turns. It runs in process, passes the contract suite, and a custom set
can be loaded with `DemoProvider::from_json`. It is not a plugin process: a
plugin wrapper around it is not provided.
