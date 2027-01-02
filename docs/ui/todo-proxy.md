# Todo tab: sources and the git proxy contract

The Todo tab of a folder shows one source, chosen per folder in Config. A folder has one todo:
the board, list, hierarchy and plan views show the same items, and the chosen view is remembered per
folder. The hierarchy view is a tree of tasks and sub-tasks; a task from a subfolder appears once
with its folder name. The plan view projects the same items on a six-week timeline (start and due
dates, today line, milestone markers for a due date alone, a "No date" tray); on a narrow screen it
falls back to a weekly list. A task of a subfolder appears with its folder name there too. The status
roadmap and the old `#/f/<folder>/plan` links open the same list (the hierarchy view for the old link).

| Source | Where the data comes from | Status |
|---|---|---|
| `native` | Scribe cards through the tickets service: `GET/POST /api/bots/v1/spaces/{space}/tickets`, `.../tickets/{id}`, `.../comments`, `.../transition`, `.../claim`, `.../release` | exists (#269) |
| `git` | The issues of a linked repository, read through the official GitHub MCP server by a proxy | **backend does not exist yet** (#278, #268); the view is built against the contract below |
| `none` | Nothing: the tab shows how to choose a source | exists |

## The choice: `todo-source`

`GET /api/bots/v1/spaces/{space}/todo-source` answers `{ "source": null | "native" | "git" | "none", "repo": null | "owner/name" }`.
`null` means the folder has not chosen: the tab shows "No todo yet" with the choices.
`POST` with `{ "source", "repo"? }` records the choice (`repo` must look like `owner/name`; a repository not given keeps the one linked; `""` unlinks it).
Same guard as every route (credential, origin, CSRF). A server without this route is read as `native`.
Code: `crates/core/src/bots/todo_source.rs` (own table `bot_todo_source`, created on first use, outside the bot schema) and
`crates/server/src/bots/todo_source_routes.rs`. The Config screen presents and writes this setting.

## Native tickets

Each ticket carries an optional period: `start_date` and `due_date`, `YYYY-MM-DD` dates or null. `POST .../tickets` accepts them at creation; `PATCH .../tickets/{id}` changes only the fields it names (`title`, `body`, `priority`, `start_date`, `due_date`, `expected_version`), and null or an empty string clears a date. A due date before the start date is refused (`400 invalid`, field `due_date`). The ticket JSON, the list and the ticket tools (`ticket_create`, `ticket_update`) carry the two fields; every ticket change still goes to the task log.

States: `open`, `in_progress`, `waiting`, `needs_you`, `needs_review`, `done`. Every move sends `expected_version`;
a refusal is shown as a plain sentence (`stale_version`, `held`, `invalid_transition`, `close_guard`, `not_holder`, `not_found`).
Moving into `waiting` asks which tickets are waited on (`waiting_on`), into `needs_you` asks the question (`question`).
The blocked reason of a card is the question (`needs_you`) or the titles waited on (`waiting`). The lease is shown with its holder
and expiry; Claim and Release are in the side sheet. The list route returns the folder and its subtree, so a card of a subfolder
carries its folder name.

## Git proxy contract (to be implemented by the proxy backend)

All routes are under `/api/bots/v1/spaces/{space}/todo-proxy`, restricted to the folder and its subtree like every space route.

### `GET todo-proxy`

```json
{
  "source": { "kind": "github", "repo": "owner/name", "url": "https://github.com/owner/name", "access": "read" },
  "connection": { "state": "ok", "last_read_at": 1735000000, "message": null },
  "milestones": [{ "title": "v2.1", "due_on": "2027-01-15" }, { "title": "v2.2", "due_on": "2027-01-29" }],
  "tickets": [
    {
      "number": 42,
      "title": "string",
      "body": "string, markdown shown as text",
      "state": "open",
      "milestone": "v2.1",
      "priority": "P1",
      "labels": ["priority:P1", "bug"],
      "assignee": "login",
      "comments": 3,
      "blocked_reason": null,
      "url": "https://github.com/owner/name/issues/42",
      "updated_at": 1735000000
    }
  ]
}
```

- `source.access`: `read` or `read_write`. Writing is offered only for `read_write` and `connection.state == "ok"`.
- `connection.state`: `ok`, `failing` (the last read failed: `tickets` is the stale copy, `last_read_at` its date), `missing` (no repository connected).
- `milestones` items are strings (title only) or objects `{ "title", "due_on" }` (`due_date` or `due` also accepted), a `YYYY-MM-DD` date. A task whose milestone has a deadline is placed on the Plan view at that deadline, as a milestone marker; a task in a milestone without a deadline stays in the "No date" tray. A task can also carry its own `start_date` and `due_date` (same date format) when the proxy knows them.
- `priority` is optional; when absent the client reads a label `priority:P1`, `priority/P2` or `priority P3`.
- Only `https://` URLs are shown as links. Texts are shown as text, never as markup. Times are epoch seconds.
- The client keeps titles and reasons of any length (the card clamps them, the sheet shows them whole).
- Status codes: `404` or `501` mean "no proxy for this folder": the tab shows "Connect a repository". Any other failure, or no answer, is
  shown as a failing connection with no data.

### `POST todo-proxy/issues` (create) and `POST todo-proxy/issues/{number}` (update)

Create: `{ "title", "body"? }`. Update: `{ "expected_updated_at", "milestone"?: string | null, "priority"?: "P1" | "P2" | "P3" | null, "state"?: "open" | "closed" }`.
The answer is `{ "ticket": <the issue as above> }`. Errors use the common shape `{ "error": { "code", "message" } }` with `stale_version`
(409, the issue changed since `expected_updated_at`), `read_only` (403) or `not_found` (404). The proxy never writes on a read-only connection.

### Columns

The board has columns by `milestone` (default, plus "No milestone"), by `priority` (P1, P2, P3, none) or by `state` (open, closed).
Moving a card between columns writes the matching field.

### Fixtures

With `?fixture=rw|ro|failing|empty|missing` in the address (and a build that has no proxy), the tab shows synthetic payloads from
`js/modules/todo/fixtures.js`: 24 invented issues with a 300-character title and a 400-character blocked reason.
Nothing is written to a server in that mode.

## Perimeter

The tab reads the folder and its subtree only: `tickets` is already restricted by the server; the proxy must apply the same rule
(a repository linked to a folder is visible in that folder and below, never in a sibling or a parent).
