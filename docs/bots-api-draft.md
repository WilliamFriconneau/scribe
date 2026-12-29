# Bots API (draft)

> **Status: draft, read half implemented.** This is the contract the bots
> front-end (`crates/server/assets/bots/`) is written against. The server
> implements the routes marked **implemented** below (#222, read-only half;
> authentication #220; routes #243). The others (tickets, chat WebSocket,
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
  `not_implemented` (501), `unavailable` (503, memory busy or locked).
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

## Chat WebSocket (not implemented)

Today `GET spaces/{id}/chat` runs the authentication and origin checks above
and then answers `501 not_implemented`. The target is: `GET spaces/{id}/chat` upgrades to a WebSocket (`ws:` or `wss:` following the
page). One socket per open space. All frames are JSON objects with a `type`.

### Client to server

```json
{ "type": "message", "text": "..." }
{ "type": "widget_action", "widget": "w-1", "action": "choose", "values": { "value": "..." } }
```

`text` is at most 4000 characters.

### Server to client

| `type` | Fields | Meaning |
|---|---|---|
| `delta` | `text` | Assistant text, appended to the current reply. |
| `agent_start` | `id`, `label`, `space`, `provider`, optional `parent` (id of an enclosing agent) | A sub-agent starts working; its output nests under it. |
| `agent_delta` | `id`, `text` | Text from that sub-agent. |
| `agent_end` | `id` | The sub-agent finished. |
| `widget` | `id`, `kind`, `props`, optional `expires`, optional `agent` (id of the sub-agent it belongs to) | A rich component (see catalogue). |
| `widget_action` | `widget`, `action`, `values`, `ok`, optional `error`, `field`, `patch`, `result`, `final` | Server answer to a client action (see below). |
| `done` | | The turn is over. |
| `error` | `message`, optional `code` | The turn failed. Shown in the conversation; the socket stays open. |

Unknown `type` values are ignored by the client. After an abnormal close the
client reconnects with a back-off (1 s doubling to 15 s), disables the composer
meanwhile, and reloads nothing it already shows.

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
  `approval.deny`, `form.submit`. The server must refuse a second settling
  action. Other actions can repeat.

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
