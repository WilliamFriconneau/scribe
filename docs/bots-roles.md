# Permanent roles

Part of the bots module. Code: `crates/core/src/roles.rs` (resolver), `crates/core/src/laws.rs`
(`effective_with`, skills), `crates/server/src/bots/roles_routes.rs` (routes),
`crates/server/src/bots/role_policy.rs` (tool policy). Tests: `crates/core/src/roles/tests.rs`,
`crates/server/tests/bots_prompt.rs`.

A **role** such as "developer" is defined once and worn by several bots. The word *role* is
reserved for these permanent, reusable profiles. How a bot behaves in a run (planner, executor,
both) is its **mode** (`docs/bots-organisation.md`).

## Where a role lives

A role is a folder under the `roles` folder of the general (Assistants) root:
`<general>/roles/<role>`. The name of the folder is the name of the role. It holds:

| What | Where |
|---|---|
| laws and truths | the usual items of the folder (laws routes of the role folder) |
| skills | rows of kind `skill` in the same base: `title` is the name, `text` is the one-line description, a blank line, then the procedure. Readers that do not know the kind ignore them |
| working method | the text set on the bot of the role folder |
| default harness, model, effort, mode | the settings row of the role folder (`bots bind <role> --provider ... --mode ...`) |
| tool ceiling | `bot_settings.tool_ceiling`, JSON array of tool names (`bots bind <role> --tool-ceiling read,grep`) |

The roles folder and each role folder are normal folders with a normal bot; the role folder bot is
the one that maintains the role.

## Wearing roles

The setting `roles` (JSON array of role names, column `bot_settings.roles`) says which roles the
bot of a folder wears. It is inherited like the harness binding: the folder's own setting, else the
nearest ancestor that sets one. `[]` is a real value: this folder wears none, whatever its ancestors
wear. Unset (`null`) follows the ancestors again. A name that is not a role of the library is
reported (`role_missing` notice) and ignored.

CLI: `scribe bots bind <folder> --account A --roles developer,reviewer`, `--roles none`,
`--roles inherit`. The names are checked against the library.

## What a bot is told

Effective instructions, in this order, each item carrying its source folder:

1. the general laws and truths (top level of the general folder);
2. the laws and truths of each role worn, in the order of the setting (`[Role developer] ...`);
3. the inherited chain of the folder (ancestors, root to leaf);
4. the folder's own items.

Then a **Rôles** section (budget 600 tokens): for each role, its working method (cut at 600
characters), its tool ceiling and the list of its skills (`name — description`), then the
contradictions found. The Organisation section marks the roles each bot wears (`rôles : developer`).
Skills that do not fit in the budget are counted in the notice, never dropped silently. The tool
`skill_read {name}` (served by the scoped memory process, read only) returns the procedure of one
skill of the roles the bot wears (at most 4000 characters); the process resolves the roles itself,
the bot cannot name another folder.

Two folders wearing the same role get identical role sections and the same role items; editing the
role (a law, a skill, the method) changes both at their next turn.

## Contradictions

Reported as `role_conflict` notices (in `effective.notices` and in the Rôles section):

- two roles with different texts under the same title: a **law** keeps both (the folder obeys
  both, so the stricter wins); for a **truth** the first role in the setting wins;
- roles that disagree on the mode: the strictest applies (plan, then exec, then hybrid);
- the same skill name in two roles: the first role's skill is used;
- tool ceilings: the intersection applies.

Truths of a role cannot be excepted by a folder (an exception targets the chain only).

## Tool ceiling

A role's ceiling is an upper bound for every bot that wears it. With several roles, the
intersection. The tools of a turn are the grant of the provider row intersected with the ceiling
(`role_policy::tools_for`): a folder can narrow, never widen. With a ceiling and no explicit grant,
the tools are the ceiling intersected with the read-only built-ins of the harness. The mode applies
first: a plan bot never goes beyond the read-only set whatever the ceiling says.

## Routes (contract for the interface)

Under `/api/bots/v1`, behind the usual guard (session or local token, origin, CSRF on writes). Errors
use the common `{ "error": { "code", "message", "field"? } }`.

| Route | Purpose |
|---|---|
| `GET /roles` | the library: `{ roles_folder, general, roles: [{ name, label, method, mode, harness, model, effort, tool_ceiling, laws, truths, skills: [{ id, name, description }], worn_by: [folder] }] }` |
| `GET /roles/{role}` | one role, skills with their `procedure`; `404 not_found` when it is not a role |
| `POST /roles/{role}/skills` | `{ name, description, procedure? }` → `201 { skill }`; name unique in the role (`409 refused`) |
| `GET /spaces/{id}/roles` | `{ own, from, roles: [{ name, label }], tool_ceiling, mode, notices, available }`: `own` is the folder's own setting (`null` inherits), `from` the folder that set what applies, `available` the names to pick from |
| `PUT /spaces/{id}/roles` | `{ roles: [name] \| null }` |
| `PUT /spaces/{id}/mode` | `{ mode: "plan" \| "exec" \| "hybrid" \| null }` (`null` = default of the place in the tree) |
| `PUT /spaces/{id}/tool-ceiling` | `{ tools: [name] \| null }`, only on a role folder (`409 refused` otherwise) |

Laws and truths of a role are edited with the laws routes of its folder
(`/spaces/{role}/laws/...`). The preview of what a bot sees is the `prompt` member of
`GET /spaces/{id}/laws` (see `docs/bots-organisation.md`), which includes the roles.

## Limits of this slice

- Roles are not yet a default of the harness binding at run time: the harness, model and effort of a
  role are shown (library, Organisation of the supervisor) and used as the default harness when
  nothing is bound above the folder, but `bots bind --provider` on the folder always wins.
- The roles folder is created by the owner like any folder; nothing creates it.
- A role is read across domains (it lives under the Assistants root): this is the one read-only
  exception to the perimeter besides the shared todo, computed by the server from the setting of
  the asking folder.
