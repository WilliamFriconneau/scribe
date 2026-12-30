# Scribe 2 interface: modules and conventions

The interface is a static front end (vanilla ES modules, no build step) in
`crates/server/assets/bots/ui/`. The server embeds every file of that directory
(`crates/server/build.rs`), so **adding a file needs no Rust edit**: it is served at
`/ui/<path>`. `/` serves the frame when the bots feature is on; the previous
interface stays at `/legacy`.

Design reference: branch `design/v2`, `docs/design/`. Components and tokens follow
`design-system.md`; keyboard and ARIA follow `accessibility.md`; phone behaviour follows
`pwa-mobile.md`.

## Layout of `ui/`

| Path | What it holds | Who edits it |
|---|---|---|
| `index.html`, `boot.js` | Page shell and the pre-paint theme and language script | the frame owner |
| `css/tokens.css` | Design tokens (light, dark, forced colours, reduced motion) | the frame owner |
| `css/base.css`, `css/components.css`, `css/frame.css` | Reset, component styles, layout | shared; add, do not rewrite |
| `js/core/` | `dom`, `store`, `i18n`, `theme`, `router`, `api`, `registry`, `host` (DOM-free where possible, unit tested) | the frame owner |
| `js/components/` | The component library (`index.js` re-exports it as `ctx.ui`) | shared |
| `js/frame/` | Sidebar, folder screen, search, menus, viewport, app wiring | the frame owner |
| `js/modules/` | **One file per tab, page and the chat** (`tab-<id>.js`, `page-<id>.js`, `chat.js`) | one agent per file |
| `js/icons.js` | The icon set (one stroke width). Add icons here only | shared |
| `locales/fr.js`, `locales/en.js` | Frame strings (French default). Same keys in both | shared |

Conventions: English in code, comments and docs; French only in `locales/`. File names
are English (the repository check rejects French words). A module that needs more than a
file puts its files in a folder named after it (`js/modules/memory/…`) and keeps
`tab-memory.js` as the entry that re-exports its default module. Styles: a module ships
its own stylesheet next to it and loads it with `ctx.useStyle(new URL("./memory.css", import.meta.url))`;
it never edits `components.css` for its own screens.

## The module interface

A module is a plain object, the default export of its file.

```js
export default {
  id: "memory",            // tab ids are fixed: status, memory, files, todo, laws, truths, config
  kind: "tab",             // "tab" | "chat" (id "chat") | "page" (connections, files, settings)
  icon: "notes",           // a name from js/icons.js
  titleKey: "tab.memory",  // i18n key of the visible label
  mount(container, ctx) {  // draw into `container`; sync or async; may return a cleanup function
    …
  },
  unmount(container, ctx) {}, // optional, runs before the container is emptied
};
```

`js/core/host.js` is the only rendering path. For each show it: aborts and unmounts the
previous module, empties the container, builds a fresh `ctx`, calls `mount`. An async
`mount` that is overtaken by another show is cleaned up and discarded. An exception draws
an error status page with a Retry button and never breaks the frame. A module is mounted
again when the folder changes (tabs, chat) or the language changes. Never use an iframe.

### `ctx`

| Field | Meaning |
|---|---|
| `ctx.folder` | `{ id, label, path: [{ id, label }], parent, node }` for tabs and the chat; `null` on global pages. `node` is the API tree node (`has_bot`, `provider`, `model`, `tickets_open`) |
| `ctx.route` | `{ view, folder, tab, rest, query }`. Sub-paths of the module are in `route.rest` (`#/f/garden/todo/12` gives `["12"]`), query in `route.query` |
| `ctx.signal` | `AbortSignal` aborted at unmount: pass it to `fetch` and to listeners |
| `ctx.api` | API client: `get(path)`, `post(path, body)` (relative to `/api/bots/v1/`, CSRF handled), plus `tree`, `config`, `messages`, `tickets`, `laws`, `providers`. Errors are `ApiError` (`status`, `code`, `offline`, `unauthenticated`) |
| `ctx.t(key, params)`, `ctx.i18n` | `t`, `lang`, `add({fr, en})`, `has`, `number`, `date`, `setLang`, `onChange` |
| `ctx.theme` | `pref` (`auto`, `light`, `dark`), `effective`, `set`, `onChange` |
| `ctx.router` | `go(route or hash)`, `href(route)`, `current`, `onChange` |
| `ctx.ui` | The component library (below); `ctx.toast(...)` and `ctx.dialog(...)` are shortcuts |
| `ctx.setBadge(n)` | Count on the module's tab (0 clears) |
| `ctx.useStyle(url)` | Load a stylesheet once |

Language: add the module's strings at the top of its file with
`ctx.i18n.add({ fr: { "memory.x": "…" }, en: { "memory.x": "…" } })` (inside `mount`, before
use), keys prefixed by the module id, one key per sentence, `{name}` placeholders, `.one` and
`.other` for counts. Never join fragments into a sentence. The unit test checks that the
frame tables have equal keys and that every `t("literal")` resolves.

## The live status and the plan tabs

Two tabs come first: `status` and `plan`. Files: `js/modules/status/` (`model.js` is pure and unit
tested in `scripts/ui-unit/status.test.mjs`, `view.js`, `status.css`, `strings.js`) and
`js/modules/plan/`. The panel opens on `status` for a folder that has sub-folders (a root folder, a
bot manager) until the person picks another tab for that folder (kept per folder); every other folder
keeps the tab used last. On a phone both are in the More sheet.

**Status** is transient and only draws what the server answered; a section without data is hidden.
The layout follows the role of the bot, not the number of bots at work: a manager (mode `plan` in
`autonomy/modes`, with "has sub-folders" as the default when no mode is known) gets the team layout
(approval banner, a row per bot, the compact plan, always present even when empty); every other bot
gets the one-agent layout (its steps: done folded, current, next).

| Section | Source |
|---|---|
| Budgets (tokens and cost, day and week, pace, reset) | `GET autonomy/budgets` (the folder's node, subtree spend); the pace is the only computed figure: the spend so far projected to the end of its window |
| Approval banner and Approve | `GET approvals` filtered to the subtree; the answer goes through the chat socket, like the approvals page |
| Bots at work | `GET spaces/{id}/tickets?include_done=1` (the whole subtree), `autonomy/status` (live runs, elapsed time), `autonomy/workers` (wall-clock budget: "time left at most"), `spaces/{id}/roles` |
| Suggestions and Discard | open, unclaimed tickets created by `bot:<folder>` where the folder is in plan mode, outside the work a goal was split into. Discard closes the ticket with a marker result; it is not counted as done |
| Plan (compact) and final goal | the plan below, and the open goal (`autonomy/goals`) whose plan ticket or folders belong to the subtree |

**Plan** is permanent and is not derived from what runs. A plan item is a native ticket that carries a
priority (the panel writes `priority: 1`), so it is on the shared todo of the domain that every bot of
the domain reads in its instructions (`domain_todo.rs`): one source for the prompt and the screen, no
schema change. A sub-task is a ticket with a `parent`, at any depth. Nothing leaves the plan when it
is done (checking is a transition to `done`, unchecking a transition to `open`; a step with open
sub-tasks cannot be closed, the server says why). Add a step or a sub-task inline (`POST
spaces/{folder}/tickets` with `title`, `priority`, and `parent` and `space` for a sub-task). Not done:
reordering siblings and an owner per item, the server has no ordering of siblings beyond creation order.

## Add or replace a tab or a global screen

1. Edit `js/modules/tab-<id>.js` (or `page-<id>.js`, `chat.js`): keep the default export,
   replace `mount`. The placeholder (`placeholder.js`) shows the empty-state pattern: icon,
   short title, one sentence, one action.
2. Nothing else is registered by hand: `js/modules/index.js` already lists the files, and
   the router, the tab strip, the phone bottom bar and the search know the fixed ids.
3. New **global screen** that is not one of `connections`, `files`, `settings`: add its id to
   `PAGES` in `js/core/router.js`, create `js/modules/page-<id>.js`, add the file to
   `modules/index.js`, add a link in `frame/sidebar.js` (and the `nav.<id>` strings). Keep that
   change in its own commit.
4. Search: `addSearchProvider(async (query, signal) => [{ group, title, subtitle, icon, hash }])`
   from `frame/search.js` adds results (notes, files, tasks) to Ctrl K.

## Components (`ctx.ui`, `js/components/index.js`)

`button`, `iconButton`, `chip`, `badge`, `status`, `tabs`, `createTree`, `row`, `boxedList`,
`group`, `banner`, `statusPage`, `skeleton`, `toast`, `openDialog` (dialog, and a bottom
sheet with `sheet: true` or on a phone), `openMenu` (popover), `installTooltips` (any element
with `data-tip`), `splitter`, `field`, `input`, `textarea`, `select`, `toggleSwitch`,
`segmented`, `keepFocusOnPress`, `icon`, `h`. Rules: every control has an accessible name
(`iconButton` requires a label, `field` a label); chips, tabs and tree rows are one line with an
ellipsis (full text in `data-tip`); no radius above 12 px around text that can wrap; a
status is a dot **and** text; use `keepFocusOnPress(sendButton)` next to a text field so a tap
does not blur it and move the layout under the finger.

## API routes in separate files

The read routes the frame needs already exist (`session`, `tree`, per-folder `config`,
`messages`, `tickets`, `laws`, `providers`). New routes go in a **new file** under
`crates/server/src/bots/` (for example `memory_routes.rs`), declared in `bots/mod.rs`, mounted
with one line in `web.rs::router` next to the others, always behind the existing guard
(authentication, origin and CSRF checks for writes). Add the client call in the module that
uses it through `ctx.api.get` and `ctx.api.post`; promote it to a named method in
`core/api.js` only when two modules need it.

## Working on the front end

- Build the server once (`cargo build --features bots`), then run it with
  `SCRIBE_UI_DIR=<repo>/crates/server/assets/bots/ui`: in a debug build the files are read
  from disk on each request, so a change shows on reload with no rebuild.
- Local single-user mode: `ARCULA_BOTS=1 ARCULA_BOTS_AUTH=local ARCULA_BOTS_LOCAL_TOKEN=<24+ characters>
  ARCULA_BOTS_LOCAL_ACCOUNT=<account>` then open `http://127.0.0.1:<port>/#token=<token>`
  (see `docs/local.md`).
- Unit tests: `node --test scripts/ui-unit`. Browser test: `node scripts/e2e/ui-frame.mjs <path to scribe binary>`
  (set `SHOTS=<dir>` for screenshots, `AXE_PATH` for a local axe-core). Add your screen's
  assertions to a script of its own next to it; do not grow `ui-frame.mjs`.
