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

## Contracts without a backend yet (fixture, shown as "Bientôt")

The screens are written against these routes. While a route answers 404 the value is kept in this
browser (`localStorage`, key `scribe.fixture.*`) and the group shows a "Soon" chip. When the route
exists the same code uses it. Shape of every route below: `GET spaces/<id>/<name>` returns
`{ own, effective: { value, from } }`, `PUT` takes `{ value }` (`null` goes back to inheritance).

| Name | Value | Inherited | Ticket |
|---|---|---|---|
| `icon` | `{ icon, color }` | no | #279 |
| `browser` | `{ granted, allow: [domain], block: [domain], session: "isolated" or "profile:<name>" }`; `browser/profiles` lists profile names | yes | #294 |
| `todo-source` | `"native"`, `"git"` or `"none"` | yes | |
| `repository` | `{ repo: "owner/name", branch, write }`; "Lier un dépôt" | no | |
| `budget` | tokens per session | yes | |
| `mode` | `"plan"`, `"exec"`, `"hybrid"`; default by tree position (root or folder with sub-folders: plan; leaf: hybrid), not inherited | no | prompt organisation |
| `roles` (per folder) | list of role ids, inherited | yes | prompt organisation |
| `roles` (library) | see `roles/store.js`: `GET/POST roles`, `PUT/DELETE roles/<id>`, `POST roles/<id>/duplicate` | | prompt organisation |
| `POST spaces/<id>/retire` | danger zone, asks for the folder name | | |
| `POST spaces` | first-run folder creation | | |
| per-client reach (add client, step 3) | list of server names | | #270 |

The GitHub preset of "Ajouter une source" is read only; its write mode is another ticket.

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
