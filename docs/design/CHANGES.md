# Changes to the design spec

## 2026-12-30, tree view, inheritance, Veilleur, import (latest)

### Tree view (Arbre), the home of the workspace
- New global entry and default start page `#/tree`: the whole organisation as a left-to-right tree diagram with orthogonal branch lines (a calm org chart, no illustration). Zoom (wheel, buttons), pan (drag), fit, mini-map, search that opens collapsed ancestors and centres the node, collapse and expand per node (default: roots and first level open, Development open), isolate a subtree.
- A node shows icon, name, bot state as shape plus text (idle, running, waiting for you, stuck, paused), an engine badge (solid when chosen on that folder, faded italic when inherited, source on hover and focus), open tasks, laws that apply, cost today, a descendants counter on the fold button, and a node menu.
- Lines flowing down show inheritance: thin grey with an arrow when the child inherits, thick accent when the child overrides.
- Assigning: a palette of available assistants (harness plus account) is dragged onto a branch. Alternatives: the node menu "Assign an assistant", the key `A` on a focused node, and picking the assistant in the palette then the branch in a searchable list (phone). One dialog sets assistant, model and effort and shows "Ce qui va changer": how many folders will use it, which keep their own choice. Applying cascades to every descendant unless a child overrides. A guided demo assigns Claude Opus on Development then overrides Project B with pi.
- Alternative for screen readers and phones: a vertical outline (`role=tree`, same data, same actions), the default below 720 px.

### Parent settings inherited, everywhere
Engine (assistant, model, account, effort), daily budget, browser and MCP grants and the todo source are set on a parent and inherited. Config shows a marker per group: "Hérité de <dossier>" with Override, or "Défini ici" with Back to inherited. Engine and budget cascade for real in the prototype; browser, MCP and todo show the marker with their existing values.

### The Veilleur
Special bot at the top of the Assistants root. Global entry "Veilleur" (and a chip on the Assistants node of the tree) opens a dedicated chat with a heartbeat strip (queue, running, stuck, last tick), a pause-all switch with a banner, an Objectifs tab (plain-sentence goals, status, tasks per branch, add a goal) and a Rythme tab (daily cap, weekly quota, budget by branch with inheritance markers).

### Import from the old tool
`#/settings/import`, linked from Harnesses and accounts and from the tree palette. Lists the accounts detected by name, kind and models only, never a key. API keys are copied server side, write only; subscription sign-ins cannot be copied and are redone once with the guided sign-in (one line says why). Afterwards the accounts, with their models, appear in Harnesses and accounts and in the palette.

### Acceptance
New assertions cover the tree (nodes, palette, mini-map, collapse, search, drag assignment with preview, inheritance badges, override, outline), inheritance markers in Config, the Veilleur (heartbeat, pause, goals) and the import (names only, accounts listed afterwards).

---

## 2026-12-30, review pass (after the visual and the flows reviews)

Implementers: these supersede the first version of the tokens and of the phone navigation.

### Tokens and system (design-system.md, css/tokens.css)
- `--ink-2` light `#4a5766` (was `#536070`), dark `#a9b3bd` (was `#9aa5b0`); `--ok`, `--warn`, `--danger` darkened in light; selected tint 10 and 16 percent; hover and pressed adjusted. 118 pairs (text on rest, hover, pressed and selected over ground and view, buttons, edges, focus rings, switch thumb, chart series) pass in `prototypes/checks/contrast.py`.
- Only two grey surfaces: `--ground` and `--view`. `--bar` and `--well` now equal `--ground`.
- Switch redrawn: off track at 3:1, thumb passes 3:1 when on; 44 px hit box on touch.
- Chart series chosen by lightness, at 3:1 or more, with labels. The colour-blind-safe claim is reworded.
- Status never colour alone: shapes for ok, warn, danger, busy.
- Type in rem; body 14 px desktop, 16 px touch; nothing below 12 px.
- Targets: 44 px touch, 24 px minimum desktop (tree chevron 24 px).
- `forced-colors` rules, names on selects, no aria-pressed on radios, focusable scroll regions, 400 percent zoom layout.
- Counters neutral, no gradients, left-aligned empty states.

### Decisions and fixes from the flows review
- Send works with the keyboard open; the bottom bar reacts to the visual viewport, not to focus.
- Home See opens the new first-level Approvals screen; every write shown in full; Refuse apart from Approve all.
- The sort proposal is the last message of the thread; the move preview shows the moved folder in After and names lost and gained laws.
- Dictation uses a microphone icon.
- No plus button duplicating a visible field; hidden when the source is read only.
- Search ignores accents and searches notes, files, tasks and laws of several folders; copy no longer says "search everywhere" when it already does.
- Phone bottom bar: Chat, Memory, Files, Todo, Laws, More.
- Claude Code connection: Copy button, nothing ticked by default, Later button, desktop note.
- Onboarding: no sidebar, one decision per screen, Skip everywhere, folder name reused, "Choose an assistant" with advanced settings.
- Harnesses keep their name with one explanation line.
- All six tab labels visible from 440 px of panel width (default panel 480 px).
- Fixtures: 55 folders, six levels.

### New owner requirements
- No Home and Memory toggle anywhere.
- Rules first: chat is the heart, rules chip, message menu and composer button create laws, truths and tasks.
- Custom tabs (sandboxed apps) with add flow, example and empty state.
- Browser access for bots: connection, per-folder grant, domain list, profiles with remote sign-in, chat card, refused domain, empty state.

### Acceptance
`prototypes/checks/acceptance.mjs` now includes assertions for each fix (see the file).

### Not done in this pass
Native swipe gestures, pull to refresh, editing an inherited law in place, per-source screens for every kind of source, a real offline queue, a screen reader pass.
