# Changes to the design spec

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
