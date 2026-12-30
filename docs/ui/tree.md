# Tree view and Veilleur: data and contracts

Files: `js/modules/page-tree.js` and `js/modules/tree/`, `js/modules/page-veilleur.js` and
`js/modules/veilleur/`. Design: `docs/design/` on branch `design/v2` (tree view, Veilleur).
Check: `node --test scripts/ui-unit` and `node scripts/e2e/ui-tree.mjs <binary>`.

`#/` shows the tree on a desktop or a tablet (a phone keeps the folder list). `#/tree?fixture=55`
(or any count up to 2000) draws invented folders with every kind of state, nothing is saved.

## Served by this branch (real)

* `GET overview`: per live folder `{ own, effective, laws, tickets_open }`. `own` is the provider,
  model and effort of its settings row (null when unbound or `demo`), `effective` the binding it
  resolves to with `from`, the folder that holds it (`bots/binding.rs`, the same resolution the
  engine uses). `laws` is the number of laws that apply, `tickets_open` the open tickets of the
  folder itself. The client resolves inheritance again after a local change and keeps the same rule.
* `POST spaces/{id}/binding` `{ provider, model?, effort? }` binds a folder (`admin::bind`, same
  validation as `scribe bots bind`); `POST spaces/{id}/binding/clear` removes it (`scribe bots unbind`).
  Extra fields (`mode`, `roles`) are ignored until the settings carry them.

## Written against a contract, on fixtures until the server serves it

Each client call treats 404 and 501 as "not served" and falls back to nothing (the tree) or to a
fixture (the Veilleur page, which says so in a banner).

* Autonomy, `docs/bots-autonomy.md`: `GET autonomy/status`, `GET autonomy/folders`,
  `GET autonomy/goals?status=all`, `POST autonomy/goals`, `PATCH autonomy/goals/{id}`,
  `POST autonomy/goals/{id}/done|cancel`, `GET autonomy/pacing`, `PUT autonomy/limits`,
  `POST autonomy/control`. The `usage` object of a pacing entry is not specified there: the client
  reads `cost` and `tokens` (or `tokens_in` + `tokens_out`) and shows "unknown" otherwise.
* Mode and roles in the bot settings (branch `feat/prompt-org`): the overview and the binding body
  carry `mode` (`plan`, `exec`, `hybrid`, or null) and `roles` (ids of the Roles library, `[]`
  to inherit). The mode is not inherited: unset means `plan` for a root or a folder with
  sub-folders and `hybrid` for a leaf. Roles are inherited from the nearest ancestor that has
  some. The library is `GET roles` `{ roles: [{ id, label }] }`. The controls show as disabled until
  the overview carries the keys.
* Disposable bots (proposed): `GET autonomy/workers[?creator=<folder>&include=disposed]` answers
  `{ workers: [{ id, creator, task, state, created_at, spent: { amount, complete }, budget:
  { amount } | null, remaining_seconds | null }] }` with `state` in `created`, `running`,
  `reported`, `disposed`; `POST autonomy/workers/{id}/stop`. The transcript opens
  `#/f/<creator>/chat?worker=<id>`.
* Budgets (proposed): `GET autonomy/budgets` answers `{ root, pools: { <folder>: Pool } }`, a pool
  being `{ allocated: { day, week }, spent: { day: { amount, complete }, week: {...} }, pace }`
  with `pace` in `go`, `slow`, `stop`; `POST autonomy/budgets/allocate` `{ parent, shares: { <child>:
  percent } }`; `POST autonomy/budgets/{folder}/pace` `{ pace }`.

Cost today per folder is not in any contract: the node shows a dash until it is.
