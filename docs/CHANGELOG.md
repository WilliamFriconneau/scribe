# Release notes

One section per version, most recent at the top. One line per change visible to the person
using Scribe. The GitHub release note links to this file instead of copying it.

## Next

- Todo and Plan: the Todo tab has a fourth view, Plan, showing the same tasks of the folder on a six-week timeline with start and due dates, a today line, milestone markers for a due date alone, a no-date tray, and a weekly list on a narrow screen; a ticket period can be set in the new-task dialog and the task sheet, and GitHub milestone deadlines place their issues on the plan. (#334)
- Next memory core: a `todo-tasks` command can turn old todo notes into tasks, keeping each note and its history, and can be undone. Nothing changes in the app until that command is run.
- Next memory core: chat messages, decisions and run results can be recorded in the same journal, which holds no message text. Nothing changes in the app until the `reconcile` command is run.
- Next memory core: tasks can be kept in the same journal as the rest, with a `reconcile` command that imports existing cards and compares. Nothing changes in the app until that command is run.
- Next memory core: one command list with its HTTP API and a much shorter tool list for assistants. Off by default; nothing changes in the app yet.
- Next memory core: it can now write folders, notes, data tables, rows and files, with the same entries as today. Nothing changes in the app yet.
- Next memory core: it now reads data tables, their rows and files as well as folders and notes. Nothing changes in the app yet.
- Checks: a blocking check (`scripts/check-bot-writes.py`) runs a folder bot turn against a throwaway instance, reads the created note back and fails when a bound folder does not receive the memory write tools.

## 2.2.25

- Todo and Plan are one list per folder: the Todo tab has board, list and hierarchy views, the chosen view is kept per folder, a parent folder lists its subfolders’ tasks with their folder path, and the status roadmap reads the same planned tasks. The separate Plan tab is gone; old plan links open the hierarchy view. (#334)

## 2.2.24

- Laws and truths are one concept, `law`, with one Laws list per folder: own laws first, then inherited laws collapsed and grouped by source folder, with a count of own and inherited laws. A child folder inherits the laws of its parent folders, and a parent folder also shows the laws of its subfolders. Existing truth rows migrate additively and once to laws with the same text, source, order and history; `truth` written through the API is accepted and mapped to `law`. A child folder can mark an inherited law as not applying, with a reason. Items at the top level of the Assistants root apply everywhere. (#276)

## 2.2.23

- Next memory core: moving a note now goes through it; a retired or replaced note is refused and must be restored first.

## 2.2.22

- The key page (API keys and transcription keys) can show a connection QR code on request: it carries the server address and the key, and is never logged.
- Renewing a key now revokes the old one immediately: a client or QR code using the old key stops working.

## 2.2.21

- Next memory core: writing and replacing a note now go through it, with the rows written beside it. Two notes of one call sending the same row now add it once.

## 2.2.20

- Retiring a note that does not exist in the given folder is now refused with a clear message.

## 2.2.19

- Next memory core: retiring, restoring, pinning, tagging and confirming a note now go through it. The answers are the same. Nothing changes in the app.

## 2.2.18

- When something cannot be saved or loaded, the message is now entirely in your language and says what happened: a server that is busy for a moment is no longer shown as not answering, and you can try again.

## 2.2.17

- A mood is now noted only with its kind and how pleasant it was: your assistant asks you for both instead of noting an incomplete one that your app could not use.

## 2.2.16

- The setup page only asks you to accept your current vaults: it no longer offers options about health data, and validating it creates no vault. What you already have stays as it is.

## 2.2.15

- The Connections and Keys pages and the filters of a folder now use plain words, records and entries, without naming a category or a product. Access already granted does not change.

## 2.2.14

- A search written as a sentence now puts a short note that holds the answer before a long text, such as a meeting transcript, that only mentions the same words in passing.

## 2.2.13

- Listing transcription keys now asks for the same access as the other key actions. The sign-in page of a one-folder app says it reads nothing outside that folder.

## 2.2.12

- The sign-in page of an app tied to one folder now says plainly that it adds data there and reads the records noted in it. Access already granted does not change.

## 2.2.11

- Searching the memory now works with a whole sentence, ignores accents and case, and knows close wordings in French and English ("date of birth" finds "born on"). Notes holding every word still come first; when they are few, or when nothing matches, the closest notes follow, marked approximate with how close they are in percent.

## 2.2.10

- Health facts noted by an assistant can be kept in a list for Apple Health. An app reads that list and says what it wrote only if you tick the new box when it signs in (off by default).

## 2.2.9

- A health app connected with a health key can now read the moods, measurements, workouts and food noted in the memory, never the entries that came from Apple Health or a device.

## 2.2.8

- Changing or removing a note alias now takes an access that can write the whole memory.

## 2.2.7

- The memory stays readable if a later version wrote kinds of entries this one does not know (needed to go back safely).
- `verify` no longer reports a broken journal when the stored data is intact (it happened with some decimal numbers).

## 2.2.6

- The Memory list now shows a note written elsewhere (another device, a bot, a connected assistant) while it is open, without reloading the page.
- A Codex bot no longer runs its opening note and its answer together.

## 2.2.5

- Installing the pi bot program no longer stops with "Unpacking failed: File exists".

## 2.2.4

- Phone: the todo board stacks its columns vertically instead of scrolling sideways, and its column pager stays hidden; filter chips, tree plan names, approval folder links, the all-files folder link, the files scope link and the chat laws chip now reach the 44 px touch target.
- Tools: `scripts/e2e/perf-load.mjs` measures every API call (size, server time, sequential chains) at scale, and `scripts/e2e/perf-phone.mjs` walks the main screens at 390x844 touch with screenshots and touch checks.
- Installing the pi bot program no longer fails with "An archive entry is outside the package folder".
- An installed Claude Code or Codex has a "Connect an account" button, and "Add an account" opens on the sign-in when one of them has no account yet.
- A very long name no longer overflows confirmation windows, and revoking the last administration key says why in your language.
- A folder bot can run its turns through Codex (not yet verified with a signed-in account); the skills bundled with Codex are turned off so that they no longer stop a turn.
- A bot asking for its laws now also gets the laws of the roles it wears.

## 2.2.3

- Folder bots of a root folder or of a folder with sub-folders have their memory, todo and ticket tools again.
- A request beyond a bot's folder is filed as a ticket in the general folder, and the bot says where.
- A folder with no model no longer answers with the demo text: the message is filed in its todo and the answer says so.
- Folder tree: creating, moving, renaming or retiring a folder through any client updates open trees without reload, keeping expanded folders, selection and scroll; an open folder that is retired says so and offers its former parent.
- Bots: built-in instructions tell every bot its environment: temporary files in `$TMPDIR` and not `/tmp`, headless Chromium works for page screenshots with `chromium --screenshot=FILE URL` (HTTPS only, no local server listening), only its working folder and folder memory, no project repository or deployment tool, and never claim code or a server exists without having read it.
- Folder bots: package or toolchain caches downloaded in the session home no longer stop a run as memory kept outside Scribe.
- Chat: a failed tool call shows its name and short reason while the trace stays folded, and an assistant message with no reply text says whether it was stopped, failed a tool, or finished empty.
- Status roadmap on a parent folder: each step shows its project label, linked to the project folder, and progress is shown per project as well as overall when steps come from several projects; the label is hidden when there is only one project.

## 2.2.1

- Speed: the interface files are kept by the browser until the next version instead of being downloaded again on every page, and are fetched together at the first visit.

## 2.2.0

- Retiring a folder now retires its bot, keeping the bot's history; declaring the folder again brings the same bot back.
- Feed views keep their grouping when a folder moves under a new parent: configured work and agent roots now match the folder itself and every ancestor, with work before agents before mine.
- Chat: messages sent while the bot is replying wait in a queue shown above the composer and run in order; each can be edited or removed before it starts, Stop keeps the queue and a page reload keeps it.
- Chat attachments: files chosen with the attach button, drag and drop or paste are stored in the folder up to 10 MB and five per message (allowed text, code, PDF and image types), shown as cards in the thread and readable by the bot.
- New folder wizard in the tree: name and parent folder, starting template (blank, software project, object to build, game campaign), bot mode, role, job description and workflow, summary before creation; cancelling creates nothing.
- Folder bots read and write notes, todo and tables in their own folder and their direct parent folder; siblings, grandparents and unrelated folders are refused, and a refusal is shown as a short translated line.
- State tab: shows the folder's state note (one note tagged `state`, kept up to date by its bot) first, rendered as a chat reply with headings, lists, tables and its update date; computed items stay below it.
- Chat: a reply is no longer cut short when the connection drops right after a message is sent.

## 2.1.1

- Folder chat: replies render Markdown (headings, emphasis, inline and fenced code, lists, quotes, rules and simple tables), and scrolling stays under the reader's control while a reply streams.
- Health: an entry that was retired stays retired when a client sends it again with the same id.

## 2.1.0

- New interface: a frame with a folder tree on the side and six tabs per folder (memory, files, todo, laws, truths, config), one layout for desktop, tablet and phone. The previous interface stays available at `/legacy`.
- Chat with widgets and approvals: replies can carry cards, tables, charts and choices, and the actions a bot proposes wait in a "To approve" list until you accept or refuse them.
- Laws and truths tabs: write, order, promote and except laws and truths per folder, with what a folder inherits shown apart.
- Todo tab: a native board and list, with a proxy view of the tickets of a connected git host.
- Memory and files tabs are scoped to the folder: pin, tag, move, history, upload and preview, plus an "all files" page.
- Search palette over folders, pages, notes and files (Ctrl+K).
- Config tab with inheritance: each setting shows whether it is set here or inherited, and from where; a first-run guide and a Roles page.
- Connections map: Scribe in the centre, the sources and tools it uses on one side and the clients that use it on the other.
- Harness manager: installs pi, OpenCode, Claude Code and Codex from their official packages (pinned version, fingerprints shown before the click, no install script, rollback), adds accounts (write-only keys, guided sign-in), lists models, tests with a real turn and binds a setup to folders with inheritance. See `docs/bots-harnesses.md`.
- Tree view with assignment: see the whole tree of folders and bots, bind a harness and model to a folder. A Veilleur page shows the watcher of the autonomy engine.
- Real bots: a folder's bot answers with a real agent on its bound harness (or the nearest parent's), with the folder's laws and truths as instructions, the memory over a scoped read-only process, native memory switched off and the write guard on. `scribe bots provider add|list|test|remove` and `scribe bots bind <folder> --provider <id> --model <model>`; see `docs/bots-first-run.md`. Errors of a harness are shown in the chat in plain words.
- Autonomy engine (off unless switched on): a heartbeat, goals told to the Veilleur, budgets of tokens and cost allocated down the tree, disposable workers, rate limits, a kill switch and `scribe bots autonomy|goal|folder|budget|worker|mode` commands.
- Modes and roles: each bot is a planner, an executor or both, and folders can wear permanent roles; the instructions of a bot describe its place in the organisation.
- Database: bot tables move from version 5 to 7 by additive, idempotent steps (autonomy tables, then three optional settings columns); 2.0.1 can still open a migrated database.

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
