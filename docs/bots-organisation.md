# Organisation of the bots in the instructions

Part of the bots module. Code: `crates/core/src/org.rs` (tree, modes, cache),
`crates/core/src/domain_todo.rs` (shared todo), `crates/core/src/prompt.rs` and
`crates/server/src/bots/prompt_build.rs` (assembly), `crates/server/src/bots/role_policy.rs`
(tool policy). French wording: `crates/core/src/prompt_text.rs`. Tests: `org/tests.rs`,
`domain_todo/tests.rs`, `prompt/tests.rs`, `crates/server/tests/bots_prompt.rs`.

Every folder has one responsible bot. A bot does not read the data of other folders: to get
something from another folder it asks that folder's bot (`/ask <folder> <question>`). Bots may
talk to each other. They keep the todo up to date.

## What a bot is told, in order

1. **Organisation** (this page).
2. **Environment**: the fixed limits of the sandbox its session runs in (below).
3. **Roles** worn (`docs/bots-roles.md`), when it wears any.
4. **Laws, truths, legacy notes, todo of the branch** (`docs/laws-and-truths.md`), the laws and
   truths in the order general, roles, ancestors, own.
5. **Todo du domaine**: the shared todo (below).
6. The text set on the bot itself.

The same builder serves the chat and the preview: `GET /api/bots/v1/spaces/{id}/laws` answers
`text` (the complete instructions of that folder's bot) and `prompt`:

```json
{ "tokens": 1234,
  "sections": [{ "name": "organisation", "label": "Organisation", "tokens": 412, "budget": 700, "omitted": 0 },
               { "name": "environment", "label": "Environnement" },
               { "name": "roles" }, { "name": "laws", "label": "Lois" }, { "name": "truths", "label": "Vérités" },
               { "name": "legacy" }, { "name": "branch_todo" },
               { "name": "domain_todo", "label": "Todo du domaine" }, { "name": "own" }],
  "mode": "hybrid", "roles": [{ "name", "label" }], "roles_from": "maison", "role_notices": [],
  "organisation": { "tokens", "full_tokens", "budget", "folders", "shown", "folded": [{ "under", "count", "reason" }] },
  "domain_todo": { "domain", "tokens", "budget", "total", "omitted" } }
```

Every section has `tokens`, `budget` and `omitted`; tokens are estimated (characters divided by
four). The Config tab shows "what the bot sees" from `text` and these sizes.

## Organisation section

A compact tree of the folders of the domain of the bot (the root folder it belongs to): name,
label, mode of the bot, the roles it wears, and a marker on the folder of the viewer
(`← tu es ici`). The bot of the general folder (the supervisor) also sees the harness and model of
each bot. The six rules come first, one sentence each (French, in `prompt_text.rs`):

> Every folder has a responsible bot. You only read your folder and its sub-folders. For information
> from another folder, ask the responsible bot (`/ask <folder> <question>`). Bots can talk to each
> other. Keep the todo up to date. Keep your folder's state note up to date: one note tagged `state`,
> created once then replaced with `supersede`.

(the French sentences are in `prompt_text.rs`; the words above are their translation). The state note (one per folder, tagged `state`) is shown first in the State tab, rendered as a chat reply with its update date; the computed items stay below it. Then its mode in one sentence. **Other domains are never expanded**: one line each with the number of
folders (a bot cannot reach them anyway: a delegation needs a common ancestor).

**Budget**: about 700 tokens for 55 folders, the whole section included. **Truncation order**, by tier,
never silently: (1) the viewer, its ancestors and its children are never cut; (2) its siblings;
(3) the other folders below it; (4) the rest of the domain, shallow first. For a planning bot (a
manager) the order of (2) and (3) is swapped: the bots below it come first. A listed folder that has
folded folders under it says `(+N non listés)`, and a notice line gives the total and the budget.
The prefix of the priority order that fits is kept (binary search over the live render).

**Modes**: `plan` ("planificateur": updates and orders the todo, helps to think, never executes),
`exec` ("exécutant": takes the next feasible ticket and finishes it with a state change and a result
comment), `hybrid` (both). The mode of a folder is its explicit setting (`bots bind --mode`,
`PUT /spaces/{id}/mode`); without one, the strictest mode of the roles it wears; without those, the
place in the tree: **root folders and folders that have sub-folders plan, leaf folders are hybrid**.
`--mode inherit-default` clears the setting. The explicit mode has one store, the `autonomy_modes`
table that the autonomy engine enforces (`PUT /autonomy/modes/{space}` writes the same row); the
prompt reads it from there (`bot_settings_of`), and the old `bot_settings.mode` column is no longer
written (a value found in it is moved to the engine table at the next refresh). The role-derived
default is still computed by the prompt only: the engine does not apply it.

**Cache and invalidation.** The section is computed from the live tree on every turn and the result is
cached per account and viewer (`OrgCache`). The key includes a fingerprint of everything the text
depends on (parents, labels, explicit modes, roles, and for the supervisor the bindings), so a move, a
rename, a retirement or a change of mode or roles is a miss and never a stale answer. `invalidate`
drops an account at once.

## Environment section

Every bot receives, right after the organisation section and before roles and laws, a short fixed
section (French wording in `prompt_text.rs`) that states what its sandbox actually allows:

- temporary files go to `$TMPDIR`; `/tmp` is not writable;
- headless Chromium works for page screenshots with `chromium --screenshot=FILE URL` (HTTPS only, no local server listening); there is no graphical browser;
- for data the bot sees only its working directory and its folder memory (plus system programs and
  tools in read-only mode); `/`, server data folders and other folders are refused;
- no project repository is in the working directory and no Git credential is provided; without a
  listed tool for it the bot does not access a repository, publish or deploy;
- the bot never claims that code, a server or a repository exists, or names its language, unless it
  read it in the folder notes or its working directory; otherwise it says it does not know and hands
  over.

The section is built in `prompt::assemble` with the other sections, so the chat and the Config
preview show the same text. It states the existing policy and never widens the sandbox
(`docs/bots-sandbox.md`).

## Todo du domaine

The **domain** is the root area of a folder (the top of its branch: Perso, Travail, Assistants...). The
shared todo is made of:

- the pinned notes tagged as todo (`todo`, `todo/*`) of any folder of the domain, shown by **title**
  and folder only (their text is never read here), counted as priority 1;
- the unfinished tickets of the domain **flagged for it**: a ticket whose priority is above 0 (0 to 9).
  Priority 0, the default, is an ordinary private card: not even its title is shown.

Sorted by priority, then age (oldest first). Each line: priority, title (80 characters), folder,
state (`open`, `in_progress`, `waiting`, `needs_you`, `needs_review`, or "note épinglée"), and the
claim (`réservé par bot:x`) or else the author (`créé par bot:x`). Budget 400 tokens; the omitted count
is in the notice.

This is the one read-only exception to the perimeter besides the roles, and it is **enforced by the
server, not by the prompt**: `domain_todo` computes the scope itself from the live tree (the folders of
the domain of the asking folder, never another), reads only the fields above and renders a bounded text.
The bot cannot ask it for other data. A bot of another domain never sees it.

A bot **adds or updates** items of its own folder, its direct parent folder (and, for a manager, the
folders below it) with the ticket tools of the scoped memory process: `ticket_create` (title, body,
priority, depends_on, space, parent), `ticket_update` (title, body, priority), `ticket_comment`,
`ticket_transition` (a duplicate is closed with `done` and a result), `ticket_claim`,
`ticket_release`, `ticket_list`, `ticket_get`. The perimeter check refuses a folder beside it or
above its parent (`outside_perimeter`) and the creator is recorded as the author. For a folder
outside its subtree and direct parent it asks that folder's bot with `/ask`; that bot adds the item
with its own tools. Splitting is a `ticket_create` with a `parent`; there is no milestone field in
this branch.

## Tool policy by mode

- **plan**: read-only built-ins of the harness (`read grep find ls` for pi, `Read Glob Grep` for claude),
  the memory tools (notes, todo and tables in its own folder and its direct parent), the ticket tools,
  `skill_read` and law proposals (`law_propose`, reserved for the triage ticket). No shell, no file write,
  no repository, no browser, no tool that writes or sends outside the memory.
- **exec** and **hybrid**: the tools granted on the provider row.
- Whatever the mode, the tool ceiling of the roles worn bounds the grant.

Enforced twice: the allow-list handed to the harness (`role_policy::tools_for`) and a check of every
tool call it reports (`role_policy::check_call`): a plan bot calling anything else is refused, the turn
is stopped and `tool_denied_by_mode` is journaled. The check applies to real harnesses; the demo
provider is unchanged.

## Autonomy engine hook (`feat/autonomy-engine`, `docs/bots-autonomy.md` there)

Not edited here. When a run ends, the engine requires **a state transition and a result comment** on
its ticket. Hooks for it, all server-side:

- the todo expectation reaches the bot through the instructions: the organisation rules ("keep the
  todo up to date"), the section rule of "Todo du domaine", and the mode sentence of an exec or hybrid bot
  ("... avec un changement d'état et un commentaire de résultat");
- the engine can build the instructions with `prompt_build::build(...)` (same builder as the chat) and
  check the end of the run with `ticket_transition` / `ticket_comment` journal rows (`card_history`);
- a plan bot never claims a ticket to execute it: the engine should only start tickets of folders whose
  effective mode (`prompt_build::mode_of`) is `exec` or `hybrid`, and give a plan bot its planning
  tasks instead (ordering, splitting);
- the engine should also reject a run of a plan bot that used a write tool outside the memory: the chat already stops it.

## Limits

- Tokens are estimated, not counted.
- The supervisor is the bot of the general folder; there is no other notion of it in this branch.
- Rows written before priorities existed are priority 0: nothing flagged, nothing shown. Set a
  priority with `ticket_update`, `POST .../tickets {priority}`, or the card tools.
- Law proposal tools are named in the policy but do not exist yet (triage ticket #275).
- Ticket tools reach a real harness through the scoped memory process, which opens the account
  database itself; encrypted accounts stay out of reach, as for the memory.
