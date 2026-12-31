# Bots: memory over STDIO and no memory outside Scribe

Status: part of the `bots` feature (#263, #266). Code:
`crates/server/src/bots/stdio_memory.rs`, `memory_session.rs`, `memory_guard.rs`
and the write guard in `bots/sandbox`. Tests: `crates/server/tests/bots_stdio_memory.rs`.

Memory reaches an agent through one door only: a scoped MCP process started by
the server for that session. Everything else an agent CLI could use to keep
notes is closed.

## Scoped STDIO process (#263)

`scribe --bots-memory-stdio --db P --account A --space S --mode ro|rw --session ID [--tools a,b] [--journal PATH]`
speaks MCP (newline-delimited JSON-RPC) on stdin and stdout. It is started by
the server, never by the agent, and it enforces the perimeter itself:

- the tool list is an allow-list (`READ_TOOLS`, plus `WRITE_TOOLS` in `rw`);
  `--tools` can only narrow it. There is no space, key, import, storage or
  administration tool, so a bot cannot widen its scope or delegate upward from
  here (delegation goes through the server, #208);
- calls run with a key limited to the space, the spaces below it and its direct
  parent folder, read only in `ro` or read and write in `rw`. Every `space`
  named in the arguments (also `also_in`, `parent`, `from`, `to`, at any
  depth) is checked against the perimeter tree before the call; the subtree
  and the direct parent are accepted, and siblings, grandparents or unrelated
  folders are refused;
- limits: 256 KiB per request, 512 KiB per response (a larger one is replaced by
  an error), 5000 calls per session; a longer line is skipped, not buffered;
- every call is journaled as a JSON line: time, session, bot (its space),
  spaces named, tool, outcome (`ok`, `error`, `refused`), code and sizes. The
  content of notes is never written to this journal. Notes and table rows
  written by a bot carry the bot as author (`bot:<space>`), so the history
  shows who changed them.

The perimeter tree is read when the process starts: a space created later is
reached by the next session.

## Requests beyond the folder

In `rw`, the process also offers `handoff` (`title`, `text`, `for_whom?`): the one thing a bot
can do outside its perimeter. It creates a ticket with priority 5 in the general folder
(`--general`, the bot's own folder when that folder does not exist), signed by the bot, and
returns its folder and number; it reads nothing. The instructions of a bot tell it to file such
a request and to say where it went. On an instance with at least one real model, a folder with
no model does not answer with the demo: the message becomes a ticket of its own todo and the
answer says so.

`scribe bots ask <folder> <message> --account <name>` runs one turn of a folder bot on the
server host, with the provider environment of the service, and prints the answer, the tools
called and the errors: the check to run after a deployment.

## Starting it for a session (interface for provider plugins)

`MemorySession::start(MemorySessionSpec)` starts the process outside the
sandbox and creates two named pipes under `channel_parent`, a folder the agent
can write (for example `<workspace>/tmp`). The agent never gets the process,
only the pipes: it is told to run the relay (`--bots-memory-relay IN OUT`),
which copies stdin and stdout to the pipes. Two server threads connect the pipes
to the process. The database path and the account stay on the command line of a
process the sandbox cannot see (no `/proc`); nothing is passed in an
environment variable.

A provider plugin must:

1. call `MemorySession::start` before it starts the provider, one per session
   (a second start with the same id is refused);
2. render `session.entry()` (a neutral `McpStdioEntry`: `name`, `command`,
   `args`, empty `env`; `mcp_servers_json()` gives the common `mcpServers` shape)
   in the provider's own MCP configuration, inside the workspace;
3. add `session.sandbox_read_only()` to `LaunchSpec::read_only` so that the relay
   executable can run inside the sandbox;
4. keep the session value alive for the provider session and drop it (or call
   `stop`) at the end: the process is killed, the threads stop, the pipes are
   removed.

## No memory outside Scribe (#266)

Four layers, none relying on a prompt:

1. **Write guard** (`SandboxPolicy::with_write_guard(WriteGuard::default())`).
   The workspace root, which is also `HOME`, is read only; only `work` (the
   working directory) and `tmp` (`TMPDIR`) are writable. A native memory folder
   (`.claude`, `.pi`, `.config/...`), a config file (`.claude.json`), an
   instruction or memory file (`CLAUDE.md`, `MEMORY.md`) or a Markdown note
   cannot be created next to them: the kernel refuses (tested). Merging only
   tightens: a child keeps the guard, writable directories are intersected, a
   child cannot add documentation paths.
2. **Scanner** (`RunGuard`). A snapshot before the run, a comparison after it
   (and at any time with `check`): new note-like files are moved to a quarantine
   directory outside the workspace, changed ones are restored when the original
   was kept (up to 256 KiB), the run fails with `memory_outside_scribe` and the
   list of findings, and each finding and the failure are journaled.
3. **Documentation allow-list** (`WriteGuard::docs_allow`, `grant_docs`).
   Existing repository documentation under a writable directory may be edited
   when a node says so; the grant is validated and journaled; children can only
   keep or narrow it. New Markdown files are never allowed.
4. **Provider capabilities** (`NativeMemory` in the plugin manifest,
   `check_declaration`, `check_probe`). A descriptor says which flags,
   variables or files turn the CLI's own memory off. The launcher refuses a
   descriptor that says it cannot, one that claims it can with no mechanism, and
   (with `Launcher::require_native_memory_declaration`, to be used for real
   agent CLIs) one that says nothing. `check_probe` is the hook for the version
   probe (#256): a CLI that reports its memory still active is refused.

### Limits

- **Names inside a writable directory.** Landlock grants rights per directory
  tree and cannot match a file name. Inside `work` a process can still create
  `notes.md` or `work/.claude/...`; the scanner then removes it and fails the
  run. A note cannot outlive the session, but it exists while the session runs.
  Call `RunGuard::check` at the end of each turn to shorten that window.
- **Heuristics.** The lists of native locations and note-like names come from
  public documentation of typical agent CLIs and may be out of date; a note
  written under an unrelated name in `work` (for example a data file) is not
  detected.
- **A read only home.** CLIs that insist on writing configuration under `HOME`
  need a declared state setting (for example a configuration directory variable
  pointing into `tmp`); the descriptor's `env` carries it.
- Only tested on a 7.x kernel; kernels without Landlock fail closed.

## Walled folders

`ARCULA_BOTS_WALLED_ROOTS` (comma separated folder names, unset by default) walls folders off in
the memory tools of bot sessions: what is in a walled folder or below it is read only by the bots
inside it, even from a parent folder, and a `handoff` filed from inside goes to the walled folder
instead of the general one. It applies to the memory process of the session, not to the web
interface or to assistants connected with their own key.
