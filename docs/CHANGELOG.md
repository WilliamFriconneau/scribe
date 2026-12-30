# Release notes

One section per version, most recent at the top. One line per change visible to the person
using Scribe. The GitHub release note links to this file instead of copying it.

## Unreleased

### Real bots


- A folder's bot now answers with a real agent: the chat uses the harness bound to the folder (or to its nearest parent), with the folder's laws and truths as instructions, the memory over a scoped read-only STDIO process, native memory switched off and the write guard on.
- `scribe bots provider add|list|test|remove` and `scribe bots bind <folder> --provider <id> --model <model>` register a harness and bind it to a folder; see `docs/bots-first-run.md`.
- Errors of a harness (missing credential, not signed in, quota, sandbox unavailable) are shown in the chat in plain words.

### Harness manager

- Harnesses: a new section (Connections, then Add source, or `/harnesses`) installs pi, OpenCode, Claude Code and Codex from their official packages (pinned version, fingerprints shown before the click, no install script, rollback), adds accounts (write-only keys, upload of a pi auth file, guided Claude Code and Codex sign-in), lists models, tests the connection with a real turn and binds a setup to folders with inheritance. French and English, with a first-run wizard. See `docs/bots-harnesses.md`.
- Providers: OpenCode plugin (`opencode acp`).

## 2.0.1

- Connections map: the connection page is a graph with Scribe in the centre, the sources and tools Scribe uses on the left and the clients that use Scribe on the right, with a "+" on each side.
- MCP servers: add any MCP server from the Connections menu (command or address, write-only secrets, test, per-tool switches, grants per folder). Presets for the official GitHub server are included.
- Memory over a scoped STDIO process for every provider session, and a write guard so that an agent cannot keep notes or memory outside Scribe.
- Providers: pi and Claude Code plugins and a provider registry with a real test (`/api/bots/v1/providers`); the interactive Claude sign-in stays manual.
- Laws and truths: standing instructions kept per folder, inherited down the tree, with general ones that apply everywhere (see `docs/laws-and-truths.md`). Each folder has a Laws tab and a Truths tab in the workspace.
- `scribe bots bootstrap`: gives every existing folder its bot and reports what it found; it never touches notes or cards.
- Signing in always honours the page that was asked for (a same-origin path only), and `/` is the workspace once signed in; Home in the memory interface goes there.
- One workspace: Memory, Files, Tickets and Connections show the selected space in the right pane, with one brand, one Home / Memory switch, one theme button and shared colours.
- The tasks board has a list view next to the kanban, with a filter by state.

## 2.0.0

- Bots: a new module, built with the `bots` feature and switched on with `ARCULA_BOTS`, lets each space have its own bots.
- The workspace has a home page at `/`; the previous interface now lives under `/mem`, and the old paths redirect to it.
- Native tickets, kept on the existing cards of a space.
- Providers: a documented contract for bot providers, run inside a sandbox, with a demo provider to start from.
- Chat with the bots over a WebSocket, with widgets the person can act on.
- Versioned API under `/api/bots/v1`.
- The repository is now in English, and the Mac app moved to its own repository.

## 0.1.96

- Explorer on a phone with large text: the bottom tab bar, the add button and the sort line stay on one line; note and table previews are no longer cut through a line.
- Phone list: a folder says it is a folder.

## 0.1.95

- Explorer: files, tables and dashboards can be renamed, moved to another folder (with who will have access, and a way back), moved to the trash and restored, keeping their identifier and content.
- Explorer: a folder inside a vault can be renamed, moved and, once empty, moved to the trash and restored.
- Explorer: a table read by a dashboard stays in its folder with it.

## 0.1.94

- Explorer: a project folder shows the render of its cover page; a folder without a render keeps its icon.
- Explorer: on phones, the sort and view buttons are 44 px high, like the other controls.
- Explorer: undoing a move keeps the list view, sort, search and page.

## 0.1.93

- Tracking: a private repository opens when the server's read-only GitHub key is placed in `code/github.token`, without changing public repositories.

## 0.1.92

- The `remember`, `remember_many` and `supersede` tools ask assistants for telegraphic text, without articles or filler, while keeping numbers, dates, names, paths, identifiers and negations exact; text meant for a person stays whole.
- Explorer: a 3MF part printed in black keeps relief and readable edges in the preview, without changing its color or the other shades.
- Tool descriptions, help, guides and starter instructions are shorter, in telegraphic style; schemas no longer repeat obvious parameter descriptions.
- Refusal and warning messages are shorter.
- Tool answers omit empty fields, except useful markers (end of page, default space, produced note, missing task); note text is never changed.
- `recall` (and the old `memory_search`) returns shorter excerpts (120 characters) with the passage around the searched word, even for a single result; `read` gives the whole note and `full: true` gives all whole texts.
- `write_debt` is now only a number in `access` and `recall`; the detail (message, examples) stays in `start`.
- `stats` returns only totals by default; `detail: true` adds the detail per space.
- `base_list` no longer gives columns by default; `base` (identifier, prefix or name) gives a single table with its columns, `full: true` their detail.
- `base_rows` truncates text values longer than 200 characters (`truncated` names the columns, `full: true` gives the whole text); `todo` truncates note bodies at 500 characters (`truncated: true`, `full: true` for the whole text). Identifiers and titles stay.
- Explorer: Bambu Studio 3MF files open with their parts and colors, even when the archive contains a large G-code; a model that is too heavy is reported without being mistaken for a damaged archive.
- Explorer: a note moves to another folder from its preview, with readers before and after, and the move can be undone.
- Explorer: a note is renamed from its preview, without changing its text or links, and the rename is undone with a button.
- Explorer: a note is moved to the trash from its preview and restored, right away or later from the folder trash. Nothing is erased.

## 0.1.91

- The address shown and copied in the site (account, connections, guide, keys, invitations) is always Scribe's main address, even if the page was opened through the old address.
- A page opened by a person on the old address redirects to the same page on the new one; assistants and applications already linked to the old address keep working without change.

## 0.1.90

- A vault can now carry its tasks as cards, with one board per vault: one card per task, columns to do, in progress and done, blocked cards marked with their reason.
- `todo` and `start` read open tasks (cards) next to notes, read-only.
- `todo`: the count now includes cards coming from notes. `notes` and `taches` give the detail, and the count stays the length of the list.
