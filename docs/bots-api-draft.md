# Bots API (draft)

> **Status: draft, read half and chat implemented.** This is the contract the
> bots front-end (`crates/server/assets/bots/`) is written against. The server
> implements the routes marked **implemented** below (#222: read-only half and
> the chat WebSocket; authentication #220; routes #243). The others (tickets,
> terminal) are still to be built: the sections that describe them are the
> target. Names and shapes may change when #222 is completed; the front-end
> keeps all HTTP and WebSocket access in `js/api.js` and `js/chat.js` so that a
> change stays local.

Related tickets: #222 (API), #220 and #237 (authentication, local profile),
#241 (widgets), #243 (routes), #223 (front-end).

## Conventions

- Base path: `api/bots/v1/`, **relative to the page**. The workspace is served
  at `/` (#243), so the routes are `/api/bots/v1/...` there. The front-end never
  hard-codes a host, so it works on a hosted origin and on a local port alike.
- JSON in and out, UTF-8. Space ids are opaque strings, URL-encoded in paths.
- Errors: HTTP status plus
  `{ "error": { "code": "invalid", "message": "Human readable", "field": "title" } }`
  (`field` is optional). Codes are stable, messages are for people.
- A `401` also carries `{ "auth": { "mode": "token" | "session", "login_url": "/mem?next=%2F" } }`
  so the front-end can show the right sign-in step (see Authentication).
  `login_url` is present in session mode only.
- Error codes in use: `unauthenticated` (401), `forbidden_origin`, `csrf`,
  `not_local` (403), `invalid` (400, with `field`), `not_found` (404),
  `not_implemented` (501), `upgrade_required` (426, not a WebSocket upgrade), `unavailable` (503, memory busy or locked).
- Timestamps are Unix seconds. `expires` fields use the same unit.
- Lists are paginated with `before` (opaque cursor) and return `next_before`
  (`null` at the end).

## Authentication

The server decides how users sign in; the front-end only needs one of two
credentials and works the same in both modes (#220, #237). Both are behind one
interface (`bots::Authenticator`); every route below, and every WebSocket
upgrade, goes through it. **There is no anonymous access.**

| Mode | `mode` | Credential | Typical use |
|---|---|---|---|
| Account session | `session` | Cookie set by the platform sign-in, sent automatically (same origin). Unsafe methods send `X-CSRF-Token` with the value from `GET session` (the same double-submit token as the rest of the site). | Hosted |
| Local single-user | `token` | `Authorization: Bearer <token>` on HTTP. | One device, loopback only |

Switches (environment): the module is off unless `ARCULA_BOTS=1`. Then
`ARCULA_BOTS_AUTH` is `session` (default) or `local`. The local mode needs
`ARCULA_BOTS_LOCAL_TOKEN` (24 characters or more) and takes the account from
`ARCULA_BOTS_LOCAL_ACCOUNT` (optional when the instance has exactly one
account). It **refuses to start** unless every address of `--bind` is a
loopback address, and on a public instance. While running it answers only a
peer on the loopback interface, with a loopback `Host` header (against DNS
rebinding) and no proxy header (`Forwarded`, `X-Forwarded-*`, `X-Real-IP`,
`CF-Connecting-IP`).

Checks made on every request, in this order:

1. Local mode only: peer, `Host` and proxy headers as above (`403 not_local`).
2. Origin (`403 forbidden_origin`): `Sec-Fetch-Site`, when sent, must be
   `same-origin` or `none`; `Origin`, when sent, must name the host the request
   was sent to (or the first `X-Forwarded-Host`, or an address of
   `ARCULA_PUBLIC_URL`). With a cookie, an upgrade must carry `Origin`, and an
   unsafe method must carry `Origin` or `Sec-Fetch-Site: same-origin`.
3. Credential (`401 unauthenticated`).
4. Session mode, unsafe methods: `X-CSRF-Token` equal to the CSRF cookie
   (`403 csrf`).

- A local install can hand the token to the page in the URL fragment
  (`/#token=...`). The front-end moves it to `sessionStorage` and removes it
  from the address bar. It is never sent in a query string. The workspace
  shell itself (`/`, `/js/*`, ...) holds no data and is served without a
  credential in local mode; in session mode `/` redirects a person who is not
  signed in to `/mem?next=%2F`.
- WebSockets cannot set headers. The credential travels either in the cookie
  (session mode) or as a subprotocol: the client offers
  `["scribe.v1", "bearer.<token>"]`; the server must answer with `scribe.v1`.
  The server checks `Origin` on every upgrade.
- A request that fails authentication is refused **before** the upgrade, with
  an ordinary HTTP `401` or `403`. A browser reports that to a page as a close
  with code 1006, not as `4401`/`4403`, so a front-end that must not retry
  after a refusal cannot tell it from a network failure. The close codes
  `4401` and `4403` are reserved for refusals decided after the upgrade is
  accepted (an expired credential, a space that is not allowed). Open point
  for the chat socket (#222): the front-end can call `GET session` after a
  failed first connection to find out.
- No anonymous access: every route below requires a credential. Unknown paths
  under `/api/bots/v1/` answer `401` before `404`.

## HTTP routes

### `GET session` (implemented)

```json
{ "user": { "id": "alice", "name": "alice" }, "mode": "session", "csrf": "opaque",
  "capabilities": { "terminal": false } }
```

`csrf` is the value of the CSRF cookie (set by this response when the browser
had none), or `null` in token mode. `user.id` and `user.name` are the account
name. `capabilities.terminal === false` hides the Terminal tab. Per-space
availability is decided by `POST spaces/{id}/terminal`.

### `GET tree` (implemented)

```json
{ "tree": [ { "id": "root", "label": "Workspace", "has_bot": true,
              "provider": "demo", "model": "demo-1",
              "template": null, "tickets_open": null, "children": [ ... ] } ] }
```

Spaces of the signed-in account that are not retired, as the memory interface
lists them (a space that only has notes is included). A space whose parent is
retired or unknown becomes a root; siblings are sorted by label. A space of
another account is never returned. `id` is the space name, `label` its label
or, without one, its name. `has_bot` is false for a space without a live bot.
`provider` and `model` come from the bot settings (`null` when not set).
`template` (`base`, `sensitive`, `dev`; unknown values are shown as plain
tags) and `tickets_open` are `null` until templates (#219) and native tickets
(#216) exist; the front-end treats `null` as "base" and 0.

### `GET spaces/{id}/messages?before=<cursor>&limit=<n>` (implemented)

```json
{ "messages": [
    { "id": "41", "role": "user", "text": "demo", "at": 1735000000 },
    { "id": "42", "role": "assistant", "text": "plain text of the reply",
      "events": [ { "type": "delta", "text": "..." }, { "type": "widget", "...": "..." } ],
      "at": 1735000003 } ],
  "next_before": "41" }
```

The first page holds the newest messages; `next_before` is the cursor of the
next older page, `null` at the end. Within a page messages are oldest first.
The cursor is opaque to clients (today the decimal id of the oldest message
of the page). `limit` is 1 to 200, default 50; a bad `before` or `limit` is
`400 invalid` with `field`. `role` is `user`, `assistant`, `system` or `tool`.
An assistant message stores the **same events** that were streamed (without
`done`), including `widget` and the `widget_action` echoes that belong to it,
so a reload shows widgets in their settled state; `events` is left out when
empty. `text` is the concatenated `delta` text and is the fallback when
`events` is missing. A space the account does not have, a retired one and a
space of another account all answer `404 not_found`.

### Tickets (not implemented)

| Route | Body | Result |
|---|---|---|
| `GET spaces/{id}/tickets` | | `{ "tickets": [Ticket] }` |
| `POST spaces/{id}/tickets` | `{ "title": "..." }` (1 to 240 chars) | `201 { "ticket": Ticket }` |
| `PATCH spaces/{id}/tickets/{tid}` | `{ "state": "open"\|"in_progress"\|"done" }` and/or `{ "claim": true }` | `{ "ticket": Ticket }` |
| `POST spaces/{id}/tickets/{tid}/comments` | `{ "text": "..." }` (1 to 600 chars) | `201 { "ticket": Ticket }` |

```json
Ticket = { "id": 1, "title": "...", "state": "open", "claimed_by": null,
           "comments": [ { "author": "bot", "text": "...", "at": 1735000000 } ] }
```

States are `open`, `in_progress`, `done`. A state the front-end does not know
is displayed as received.

### `GET spaces/{id}/config` (implemented, read only)

```json
{ "has_bot": true, "inherits": true,
  "provider": "demo", "model": "demo-1", "effort": "medium",
  "context_tokens": 8000, "budget_tokens": null,
  "template": null, "repo_url": null, "key_ref": null,
  "instructions": [ { "space": "root", "label": "Workspace", "text": "..." } ] }
```

Settings of the bot of the space; a field that is not set is `null`.
`instructions` is the stored chain from the root to the space: it starts at
the space and goes up through the parents while the bot of the current space
inherits (`inherits`), then is returned root first. A space without a bot
yields its own entry with empty text. It is the raw chain, not the prompt of
the prompt builder (#206). `template`, `repo_url` and `key_ref` are `null`
until their tickets (#219, #215) exist; `key_ref` will be a **reference name
only**: secrets are never returned by the API. Editing configuration is out of
scope for the first front-end.

### `POST spaces/{id}/terminal` (placeholder, #221)

The front-end calls this only when the Terminal tab is opened, and opens a
WebSocket only if the answer says so.

```json
{ "available": false, "reason": "Terminals are switched off on this server." }
{ "available": true, "url": "spaces/{id}/terminal/ws", "ticket": "short-lived" }
```

`url` is relative to the API base (or an absolute `ws(s)` URL). The ticket is
single-use and short-lived (#220) and travels as the subprotocol
`ticket.<ticket>` next to `scribe.v1`. Frames are JSON:
`{"t":"o","d":"output"}` from the server, `{"t":"i","d":"input"}` and
`{"t":"r","cols":80,"rows":24}` from the client.

## Chat WebSocket (implemented, demo provider only)

`GET spaces/{id}/chat` upgrades to a WebSocket (`ws:` or `wss:` following the
page). One socket per open space, any number of sockets per space. All frames
are JSON objects with a `type`.

Before the upgrade, the checks of the Authentication section run and a refusal
is an ordinary HTTP answer: `401`, `403` (origin, CSRF, not local), `404` (a
space that is not the account's, or whose bot was retired), `400` (the
`scribe.v1` subprotocol was not offered, or `after` is not a number), `426` (the
request is not a WebSocket upgrade). The server answers with the subprotocol
`scribe.v1`.

A space gets its bot row the first time it is chatted with or asked (bot
management is a later ticket). The provider of a space is the `provider` of its
settings, `demo` when not set; only the demo provider exists for now.

### Client to server

```json
{ "type": "message", "text": "..." }
{ "type": "widget_action", "widget": "r7-w-1", "action": "choose", "values": { "value": "..." } }
{ "type": "cancel" }
```

`text` is 1 to 4000 characters after trimming. A turn runs on the server and
not on the socket: closing the socket does not stop it. One turn runs at a time
per space; a message sent meanwhile is answered with an `error` (`busy`) and a
`done`. `cancel` stops the running turn at every level (nested bots included);
it is a no-op when idle. Frames over 32 KiB close the socket. Unknown `type`
values are ignored.

### Server to client

Every frame carries `seq`, a number that increases by one per frame within a
space. The frames of a turn are broadcast to every socket of the space.

| `type` | Fields | Meaning |
|---|---|---|
| `delta` | `text` | Assistant text, appended to the current reply. |
| `agent_start` | `id`, `label`, `space`, `provider`, optional `parent` (id of an enclosing agent) | A delegated bot starts working; its output nests under it. |
| `agent_delta` | `id`, `text` | Text from that bot. |
| `agent_end` | `id` | The bot finished (or was stopped). Every started agent ends before `done`. |
| `tool_call`, `tool_result` | `id`, `name`, `input` / `content`, `is_error`, optional `agent` | A tool the bot used. Inputs and results are bounded. Clients may ignore them. |
| `widget` | `id`, `kind`, `props`, optional `expires`, optional `agent` | A rich component (see catalogue). Ids are unique within the space. |
| `widget_action` | `widget`, `action`, `values`, `ok`, optional `error`, `field`, `patch`, `result`, `final` | Server answer to a client action (see below). |
| `done` | `stop` (`end_turn`, `cancelled` or `error`) | The turn is over. |
| `error` | `message`, `code`, optional `retryable` | The turn failed (always followed by `done`), or a frame of this client was refused (`invalid`, `busy`). The socket stays open. |
| `resync` | `seq` | Sent first after a reconnection that cannot be resumed: reload the stored messages. |

Unknown `type` values are ignored by the client.

### Reconnecting

The client remembers the highest `seq` it received and reconnects with
`?after=<seq>` (back-off 1 s doubling to 15 s, composer disabled meanwhile).
The server keeps the last 2000 frames of each space in memory and sends the
ones after `seq`, in order and without repeating any, then continues live. If
`after` is ahead of the server (it restarted) or older than the buffer, the
first frame is `resync` and nothing is replayed. A client too slow to keep up
is closed with code `1013` and resumes the same way. Without `after`, nothing
is replayed (the stored messages are the history).

### What is stored

The user message, then one assistant message per turn with the same events that
were streamed (text of the same speaker merged, `seq` and `done` left out), and
one run per turn (and per delegated bot, with the run that asked as parent).
Text, events, tool payloads and the audit details are bounded; output past the
bound is dropped and marked. Widgets are stored as soon as they are sent, so
they can be acted on while the turn is still running. Refusals, delegations and
widget actions are journaled in `bot_audit` (kinds `delegation`,
`delegation_via_ancestor`, `delegation_denied`, `event_denied`,
`widget_refused`, `widget_action`, `widget_action_refused`, `widget_settled`,
`turn_cancelled`).

### Perimeter and delegation (#207, #208)

A bot reads and writes only its own subtree. Every event of a provider is
checked before it is forwarded or stored: a `space` named by a widget or a tool
call must be the bot's own space or below it, and a delegation must be
routable. A refused event is replaced by a line of text, journaled, and its
nested events and tool result are dropped.

A delegation hands a *question*, never the context, to another space and
returns a short answer: down to a descendant, up to an ancestor, or to any
other space through the lowest common ancestor (shown as a relay agent, and
journaled as `delegation_via_ancestor`). A space with no common ancestor, an
unknown space and a space of another account are refused and journaled. Nested
agents stream under `agent_start` / `agent_delta` / `agent_end` with `parent`.
**Depth is limited to 4 levels by a fixed constant, as a stopgap**; fan-out,
budgets and the other caps are #251.

### Demo script

With the demo provider, the text of the person selects a fixture (whole words,
case-insensitive; see `crates/server/src/bots/demo_script.rs`): `table`,
`chart`, `line`, `form`, `ticket`, `note`, `tasks`, `code`, `file`, `choices`,
`approval` give the widget of that kind (several words give several widgets),
`demo` or `everything` gives all eleven, `delegate` / `ask <space>` /
`escalate` / `ask a sibling` / `chain` exercise the routes, and `slow`,
`error`, `tools` run the built-in fixtures. The options of the choices widget
are phrases that select the other fixtures.

## Widgets (#241)

A widget is **data**, never markup. The client renders a fixed catalogue from
`props` with `textContent` only: no HTML, script, style or URL from a message
is ever executed. Links are only drawn for same-origin absolute paths
(`/mem/...`); anything else (`javascript:`, `//host`, `data:`) is shown as
text. Unknown `kind` and malformed `props` degrade to readable text. The
server validates every widget against a schema, applies the perimeter to the
data and to each action, and journals actions (#241); the front-end does not
rely on that for safety.

### Actions and answers

The client sends `widget_action`. The server answers with a `widget_action`
event on the same socket:

- `ok: true`: optional `patch` (kind-specific fields to merge, see below),
  optional `result` (a sentence shown under the widget).
- `ok: false`: `error` (text) and optionally `field` (name of the form field
  at fault). The widget stays usable.
- `final`: optional boolean. When absent the client treats these as settling the
  widget (controls disabled, state `done`): `choices.choose`, `approval.allow`,
  `approval.deny`, `form.submit`. The server refuses a second settling action
  (the claim is one unique row, so two concurrent attempts cannot both win).
  Other actions can repeat.

The server validates an action against the widget **as stored**, never against
what the client says about it: the id must belong to a widget of this space (an
id of another space or account is unknown), the kind must offer the action, the
`expires` time must not have passed, a widget whose `props` carry a `version`
only accepts an action that sends the same `values.version`, and the values
must fit the stored widget (an option it offered, the fields of the form with
their `required`, `min`, `max`, `options`). Data inside the widget goes through
the perimeter again. A refused action is answered with `ok: false` and the
reason (and `field`); it never reaches the provider, and is journaled. An
accepted action is journaled and fed back to the provider: the option picked in
`choices` continues the conversation as a message, approvals and forms as a
notice. Tickets (#216) do not exist yet, so the ticket actions are validated and
echoed but change nothing.

A follow-up turn (`delta`, widgets, `done`) may come after the echo.
`expires` (Unix seconds) disables the controls once passed.

### Catalogue

| `kind` | `props` | Actions (`values`) | `patch` |
|---|---|---|---|
| `choices` | `prompt`, `options: [{label, value}]` | `choose` (`{value}`) | |
| `approval` | `tool`, `summary`, `args: {}` | `allow`, `deny` | |
| `ticket` | `ticket_id`, `title`, `state`, `space`, `claimed`, `comments: [{author?, text}]` | `claim`, `comment` (`{text}`), `state` (`{state}`) | `{claimed, state, comment}` |
| `table` | `title`, `columns: [text]`, `rows: [[text]]` | | |
| `bar_chart` | `title`, `unit?`, `data: [{label, value}]` | | |
| `line_chart` | `title`, `unit?`, `data: [{label, value}]` | | |
| `form` | `title`, `submit`, `fields: [{name, label, type, required?, min?, max?, options?, default?}]`, `type` is `text`, `select` or `checkbox` | `submit` (`{<name>: value}`) | |
| `note` | `title`, `space`, `excerpt`, `href?` | `open` | |
| `tasks` | `title`, `items: [{label, done}]` | | |
| `code` | `title`, `lang`, `code` (`diff` colours `+`, `-`, `@@` lines) | | |
| `attachment` | `name`, `mime`, `size` (text), `space`, `href?` | | |

Form validation runs in the browser (required, `min`/`max` length, checkbox
must be checked) for quick feedback and again on the server, whose refusal comes
back with `field`. Select `options` may be strings or `{label, value}`.
Examples of every kind live in `crates/server/assets/bots/dev/fixtures.js`.

Providers that only emit text can use the `render_widget` tool described in
#241 to produce these events.

## Routes of the site and serving (#243)

- `/` is the bots workspace when the module is compiled in (`bots` feature)
  and switched on (`ARCULA_BOTS=1`); otherwise it redirects (`307`) to `/mem`.
- The memory interface is served under `/mem` (`/mem` is its sign-in and home
  page). A GET or HEAD of a page at its previous path (`/app`, `/app/...`,
  `/aide`, `/account`, `/voice`, `/join`, ...) gets a permanent redirect
  (`308`) to the same path under `/mem`, query string kept. The list lives in
  `crates/server/src/mem.rs`. Form posts and script calls of those pages keep
  their paths.
- Not moved: `/mcp`, `/mcp/info`, `/token`, `/register`, `/revoke`,
  `/authorize`, `/.well-known/*`, `/healthz`, `/auth/*`, `/login`, `/logout`,
  `/voice/*` (API) and `/v1/*`, the static files (`/logo.svg`, fonts,
  `/dash/vendor/*`, `/codemap/*`).
- Reverse proxies need no change: nothing is host-specific, and `/mem`,
  `/api/bots/` and `/` all go to the same upstream.

The front-end is plain static files in `crates/server/assets/bots/`: no build
step, no CDN, no external request. All paths inside are relative, so they work
whether the directory is served at `/` or elsewhere. They are embedded in the
server binary.

- Served at `/`: `index.html`, `app.css`, `manifest.webmanifest`, `sw.js`,
  `icon.svg`, `icon-192.png`, `icon-512.png`, `icon-maskable-512.png`,
  `js/*.js`, and `vendor/xterm/*` (loaded only when a terminal is available).
  A test fails if a file of the directory is neither embedded nor `dev/`.
  The shell has its own Content-Security-Policy (same-origin scripts, no
  inline script).
- `sw.js` must be served from the scope root with a JavaScript content type.
  It only touches its own shell files, never `/api`, WebSockets or `/mem`.
- `dev/` (mock API and test page) is **not** embedded.
- The Home / Memory switch is in the header. Home links to `./`, Memory to the
  value of `<meta name="scribe-mem-url">` (default `/mem`). The memory UI has
  the matching "Home" link in its navigation when the workspace is on.

Try it without the server: serve `crates/server/assets/` over HTTP and open
`/bots/dev/index.html` (mock API; add `?terminal=1` or `?auth=token` to try
those paths) or `/bots/dev/widgets-test.html` (widget catalogue test).
`node scripts/bots-ui-check.mjs` runs both in Chromium.
