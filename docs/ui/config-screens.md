# Configuration screens of the Scribe 2 interface

Modules: `tab-config.js` (folder Config tab), `page-connections.js`, `page-settings.js` (with the
harness and account screens), `page-onboarding.js` (first run), `page-roles.js`. Code lives in
`crates/server/assets/bots/ui/js/modules/<module>/`; tests: `scripts/ui-unit/harness-inherit.test.mjs`,
`scripts/ui-unit/module-strings.test.mjs`, `scripts/e2e/config.mjs`.

## What uses a real backend

| Screen | Routes |
|---|---|
| Config, engine rows | `harness/folders` (read and `PUT`: provider, model, effort per folder; the nearest ancestor that sets a field wins), `harness/overview`, `harness/models`, `providers/<id>/test` |
| Config, MCP servers | `mcp-servers`, `mcp-servers/<id>/grants` (`PUT`, `DELETE`): tighten-only |
| Connections | `connections` (new, `bots/connections_routes.rs`: the nodes of the map as data, and `connections/<node>/revoke`), `mcp-servers/*`, `harness/overview` |
| Settings, harness screen | `harness/*` (catalogue plan, install job, accounts, guided sign-in, bind) |
| Import of a previous tool's keys | `harness/legacy-import`, `harness/legacy-import/run`, CLI `scribe bots import-legacy-accounts` |
| Onboarding | `harness/overview` (`needs_setup`), `harness/bind`, `tree` |

## Served routes in a shape of their own, and contracts without a backend yet

Served and used for real (no browser copy, no "Soon"; adapters in `modules/config/served.js` and `modules/roles/store.js`):

| Screen | Routes |
|---|---|
| Config, Mode | read `GET autonomy/modes` (`explicit`, effective `mode`, `source`), write `PUT spaces/<id>/mode` `{ mode }`. One store: the autonomy engine's table; the prompt reads the explicit mode from it (`bot_settings.mode` is no longer written, a value found there is moved over once) |
| Config, Roles worn | `GET/PUT spaces/<id>/roles` (`{ own, from, roles, available }`, `{ roles }`) |
| Roles page | `GET roles`, `GET roles/<name>`, `POST roles/<name>/skills`, `PUT spaces/<role>/mode`, `PUT spaces/<role>/tool-ceiling`, `POST spaces/<role>/binding[/clear]`. A role is identified by its folder name |
| Config, task source and repository link | `GET/POST spaces/<id>/todo-source` (`{ source, repo }`; `repo: ""` unlinks). One choice per folder, not inherited, and "not chosen" cannot be restored |

Not served (the screens say so): create, rename, duplicate and delete a role, its working method, editing existing skills, the text of laws and truths from the Roles page (edited in the role folder).

The remaining contracts have no route. The screens are written against them: while the route is absent the value is kept in this
browser (`localStorage`, key `scribe.fixture.*`), the group shows a "Soon" chip, and the route is not called (`served: false` in
`contract.js`, so the console stays clean). Shape of every route below: `GET spaces/<id>/<name>` returns
`{ own, effective: { value, from } }`, `PUT` takes `{ value }` (`null` goes back to inheritance).

| Name | Value | Inherited | Ticket |
|---|---|---|---|
| `icon` | `{ icon, color }` | no | #279 |
| `browser` | `{ granted, allow: [domain], block: [domain], session: "isolated" or "profile:<name>" }`; `browser/profiles` lists profile names | yes | #294 |
| `repository` options | `{ branch, write }` of the linked repository (the repository itself is in `todo-source`) | no | |
| `budget` | tokens per session | yes | |
| per-client reach (add client, step 3) | list of server names | | #270 |

The GitHub preset of "Ajouter une source" is read only; its write mode is another ticket.

No route creates or retires a folder either, and there the screens ask for nothing: the first run offers existing folders
only and links to the add-client wizard (a connected assistant with the write right has `space_create`), and the danger zone
links to the file explorer (bins an empty folder that sits inside another one) or, for a top folder, to the same wizard
(`space_retire`).

## Reusable parts for the tree view

- `modules/harness/inherit.js`: pure functions (`stateOf`, `resolveField`, `reachOf`, `descendantsOf`).
- `modules/harness/setting-row.js`: a row with the source chip, "Remplacer ici" and "Revenir à l'héritage".
- `modules/harness/assignment.js`: `harnessAssignment({ ctx, folderId, data, reload })` returns the four
  rows (harness, account, model, effort) for any folder, with the effective value and its source.

## Import from a previous tool

`scribe bots import-legacy-accounts --account <name> --vault <path> [--providers-home <path>] [--dry-run]
[--only NAME ...]`. The path of the key store is never built into the program: it comes from `--vault` or
`ARCULA_BOTS_LEGACY_VAULT`. Only entries named in an allow list of model provider keys
(`OPENCODE_API_KEY`, `MISTRAL_API_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`,
`GROQ_API_KEY`, `XAI_API_KEY`, `GEMINI_API_KEY`, `GOOGLE_API_KEY`) are read; other entries are counted, never
named, and never kept. Keys go into one pi account (`legacy-import`, `auth.json`, mode 0600), and the files are
handed to the owner of the providers home when the command runs with more privileges. The report holds names
only. Subscription sign-ins are redone through the guided sign-in. Accepted formats: a JSON object, dotenv
lines, or a folder with one file per entry; the real format of the previous tool was not observed.
