# Bots API (draft)

> **Status: draft.** This is the contract the bots front-end
> (`crates/server/assets/bots/`) is written against, so that the front-end and
> the server (#222) can be built independently. Nothing here is implemented by
> the server yet. Names and shapes may change when #222 is specified; the
> front-end keeps all HTTP and WebSocket access in `js/api.js` and `js/chat.js`
> so that a change stays local.

Related tickets: #222 (API), #220 and #237 (authentication, local profile),
#241 (widgets), #243 (routes), #223 (front-end).

## Conventions

- Base path: `api/v1/`, **relative to the page**. The workspace is served at
  `/` (#243), so the routes are `/api/v1/...` there. The front-end never
  hard-codes a host, so it works on a hosted origin and on a local port alike.
- JSON in and out, UTF-8. Space ids are opaque strings, URL-encoded in paths.
- Errors: HTTP status plus
  `{ "error": { "code": "invalid", "message": "Human readable", "field": "title" } }`
  (`field` is optional). Codes are stable, messages are for people.
- A `401` also carries `{ "auth": { "mode": "token" | "session", "login_url": "/login" } }`
  so the front-end can show the right sign-in step (see Authentication).
- Timestamps are Unix seconds. `expires` fields use the same unit.
- Lists are paginated with `before` (opaque cursor) and return `next_before`
  (`null` at the end).

## Authentication

The server decides how users sign in; the front-end only needs one of two
credentials and works the same in both modes (#220, #237).

| Mode | Credential | Typical use |
|---|---|---|
| Session | Cookie set by the platform sign-in, sent automatically (same origin). Unsafe methods send `X-CSRF-Token` with the value from `GET session`. | Hosted, OIDC |
| Token | `Authorization: Bearer <token>` on HTTP. | Local single-user install |

- A local install can hand the token to the page in the URL fragment
  (`/#token=...`). The front-end moves it to `sessionStorage` and removes it
  from the address bar. It is never sent in a query string.
- WebSockets cannot set headers. The credential travels either in the cookie
  (session mode) or as a subprotocol: the client offers
  `["scribe.v1", "bearer.<token>"]`; the server must answer with `scribe.v1`.
  The server checks `Origin` on every upgrade.
- Unauthenticated requests get `401`; a WebSocket upgrade that fails
  authentication closes with code `4401` (and `4403` for a refused origin or
  space). The front-end does not retry after these two codes.
- No anonymous access: every route below requires a credential.

## HTTP routes

### `GET session`

```json
{ "user": { "id": "u1", "name": "Ada" }, "mode": "session", "csrf": "opaque",
  "capabilities": { "terminal": true } }
```

`capabilities.terminal === false` hides the Terminal tab. Per-space
availability is decided by `POST spaces/{id}/terminal`.

### `GET tree`

```json
{ "tree": [ { "id": "root", "label": "Workspace", "provider": "demo",
              "template": "base", "tickets_open": 0, "children": [ ... ] } ] }
```

Only spaces the user may see are returned (the perimeter is enforced by the
server, #207). `template` is `base`, `sensitive` or `dev`; unknown values are
shown as plain tags.

### `GET spaces/{id}/messages?before=<cursor>`

```json
{ "messages": [
    { "id": "m1", "role": "user", "text": "demo", "at": 1735000000 },
    { "id": "m2", "role": "assistant", "text": "plain text of the reply",
      "events": [ { "type": "delta", "text": "..." }, { "type": "widget", "...": "..." } ],
      "at": 1735000003 } ],
  "next_before": null }
```

Oldest first within the page. An assistant message stores the **same events**
that were streamed (without `done`), including `widget` and the `widget_action`
echoes that belong to it, so a reload shows widgets in their settled state.
`text` is the concatenated `delta` text and is the fallback when `events` is
missing.

### Tickets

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

### `GET spaces/{id}/config` (read only in this version)

```json
{ "provider": "demo", "model": "demo-1", "effort": "medium", "template": "dev",
  "repo_url": "https://example.invalid/repo.git", "key_ref": "deploy-key",
  "instructions": [ { "space": "root", "label": "Workspace", "text": "..." } ] }
```

`instructions` is the inherited chain from the root to the space. `key_ref` is
a **reference name only**: secrets are never returned by the API (#215).
Editing configuration is out of scope for the first front-end.

### `POST spaces/{id}/terminal`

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

## Chat WebSocket

`GET spaces/{id}/chat` upgrades to a WebSocket (`ws:` or `wss:` following the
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

## Front-end files and serving (#243)

The front-end is plain static files in `crates/server/assets/bots/`: no build
step, no CDN, no external request. All paths inside are relative, so they work
whether the directory is served at `/` (the target of #243) or elsewhere.

- Serve at `/`: `index.html`, `app.css`, `manifest.webmanifest`, `sw.js`,
  `icon.svg`, `icon-192.png`, `icon-512.png`, `icon-maskable-512.png`,
  `js/*.js`, and `vendor/xterm/*` (loaded only when a terminal is available).
- `sw.js` must be served from the scope root with a JavaScript content type.
  It only touches its own shell files, never `/api`, WebSockets or `/mem`.
- Do **not** embed `dev/`: it holds the mock API and the test page.
- The Home / Memory switch is in the header. Home links to `./`, Memory to the
  value of `<meta name="scribe-mem-url">` (default `/mem`). The memory UI needs
  the matching switch (not part of this front-end).

Try it without the server: serve `crates/server/assets/` over HTTP and open
`/bots/dev/index.html` (mock API; add `?terminal=1` or `?auth=token` to try
those paths) or `/bots/dev/widgets-test.html` (widget catalogue test).
`node scripts/bots-ui-check.mjs` runs both in Chromium.
