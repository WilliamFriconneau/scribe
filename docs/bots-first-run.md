# Bots: first run with a real harness

Status: part of the `bots` feature. Code: `crates/server/src/bots/admin.rs` (the commands),
`binding.rs` (which provider a folder uses), `engine.rs` (the turn through the provider).
Tests: `crates/server/tests/bots_real_bot.rs`.

This page takes an instance where the module is deployed (`ARCULA_BOTS=1`, a provider home and a
workspace root configured, see `docs/bots-providers.md`) to a first answer from a real harness in
the existing chat. No screen is needed: the harnesses are managed from the command line.

## What happens in a turn

1. A message arrives on the chat socket of a folder. The server finds the **binding** of the
   folder: its own provider, else the one of its nearest ancestor, else none. A folder with none is
   answered by the demo provider, as before. (The `demo` value that `bots bootstrap` writes on
   every folder means "not bound": it never hides the binding of an ancestor.)
2. The provider is built from its registry row and started in the sandbox with:
   - the system prompt: the organisation of the folders and the mode of the bot, its roles, the
     effective laws and truths of the folder (the general folder first), the pinned notes of the
     branch and its todo, the shared todo of the domain, within their budgets, then the text set
     on the bot (`docs/bots-organisation.md`, `docs/laws-and-truths.md`);
   - the tools of the harness: those of the provider row, narrowed by the mode of the bot (a planning
     bot keeps read-only built-in tools) and by the tool ceiling of its roles;
   - the Scribe memory of the folder as the only memory: one scoped STDIO process per turn,
     bound to the account, the folder and read-write mode (own folder and direct parent), journaled
     per call (`docs/bots-memory.md`).
     The native memory of the harness is switched off and the write guard is on
     (`docs/bots-sandbox.md`);
   - the earlier messages of the folder, at most 12 messages and 6000 characters, in front of the
     new message. The harness session itself is not reused: each turn is a fresh session, so the
     history comes from the stored messages.
3. The events stream to the chat as for any provider. The message and the run are stored. The
   tokens are on the run row, and a `run_usage` row of the audit journal of the folder holds the
   provider, the model, the tokens and the cost in US dollars.
4. A failure is an ordinary `error` event followed by `done` with `stop: "error"`, in plain words
   (no credentials, not signed in, usage limit, sandbox not available, program not found, model
   not available, timeout). It never carries a path or a secret.
5. Cancelling (the `cancel` frame) stops the harness and every delegation below it.

Delegation: a harness does not decide delegations itself. A message that starts with
`/ask <folder> <question>` hands the question to that folder (named by its space name or its label).
The question travels the same routes and perimeter as before; the asked bot runs on **its own**
binding, with its own memory perimeter, and only the question (not the conversation) reaches it.

The memory process reads and writes in the own folder and its direct parent: a bot recalls, reads
and lists notes in its subtree and direct parent, and creates or updates notes, todo and tables in
its own folder and its direct parent. A write to a sibling, a grandparent or an unrelated folder is
refused, journaled and shown as a short translated refusal in the chat. A plan bot keeps the same
memory scope; it still executes nothing outside the memory.

## Owner steps (once, from the server)

The commands work on the account database of the instance, like `scribe bots bootstrap`
(`--account`, global `--db`, or `--account-db` to point at a copy). Run them as the service user,
with the same environment as the service (`ARCULA_BOTS_PROVIDERS_HOME` and
`ARCULA_BOTS_WORKSPACE_ROOT`), so that the credential file is found and the sandbox applies:

```sh
sudo -u arcula env ARCULA_BOTS_PROVIDERS_HOME=/var/lib/arcula/providers \
  ARCULA_BOTS_WORKSPACE_ROOT=/var/lib/arcula/bots-work \
  scribe --db /var/lib/arcula/arcula.db bots <command> ...
```

Replace `<account>` with the account id and `<folder>` with a space name.

```sh
# 1. every folder gets its bot (safe to repeat; writes the demo provider as the default)
scribe bots bootstrap --account <account>

# 2. register the pi harness; the credential is the folder pi-go under the provider home
scribe bots provider add --account <account> --id pi-go --kind pi \
  --executable /opt/pi/node_modules/.bin/pi --read-only /opt/pi \
  --credential-ref pi-go --default-model opencode-go/deepseek-v4.1-flash \
  --effort low --budget-usd 0.2

# 3. check the registration: `credentials_present` must be true (the file is not read)
scribe bots provider list --account <account>

# 4. one real model call (a few cents at most): version probe, sandbox, credential, answer
scribe bots provider test pi-go --account <account>

# 5. bind a folder; its subfolders follow unless they have a binding of their own
scribe bots bind <folder> --account <account> --provider pi-go

# undo
scribe bots unbind <folder> --account <account>
scribe bots provider remove pi-go --account <account>      # refused while a folder is bound
```

After the service is restarted with the new binary, open the chat of the folder and write. The
registry is read at each turn: a binding made while the service runs applies to the next message.

### Claude Code

Sign in once as the service user in its own configuration folder, then register it the same way:

```sh
sudo -u arcula env CLAUDE_CONFIG_DIR=/var/lib/arcula/providers/claude-main /opt/claude/claude-2.1.322
# inside: /login, then leave

scribe bots provider add --account <account> --id claude-main --kind claude \
  --executable /opt/claude/claude-2.1.322 --credential-ref claude-main \
  --effort low --budget-usd 0.5
scribe bots provider test claude-main --account <account>
scribe bots bind <other-folder> --account <account> --provider claude-main
```

`provider list` shows `credentials_present: false` until the login has written
`.credentials.json` in that folder.

## When it does not answer

| What the chat says | What it means | What to do |
|---|---|---|
| no credentials on this server | the credential file under the provider home is missing | check `provider list`, put the file at `<home>/<credential_ref>/` |
| not signed in, or its credential was refused | the provider rejected the credential, or pi found no usable key (see below) | sign in again (Claude) or renew the key (pi) |
| usage limit or budget | the provider's quota, or the budget of the row, is spent | wait, or raise `--budget-usd` |
| protected environment not available | Landlock is not available to the service | see `docs/bots-sandbox.md` |
| program cannot be started / model not available | wrong `--executable`, wrong `--default-model` | fix the row (`remove`, `add`) |

`provider test` gives the same reasons with their codes (`credential_missing`, `unauthenticated`,
`over_budget`, `sandbox_unavailable`, `version_refused`, `model_unavailable`,
`executable_unavailable`, `timeout`, `provider_error`).

## The pi credential must be a literal key

pi reads its key from `auth.json` in its agent folder. The entry for OpenCode Go is
`{"opencode-go": {"type": "api_key", "key": "<the key>"}}`. pi also accepts a key written as a
command, `"key": "!<command>"`, and runs that command to get the key. Under the service this does not
work: the harness runs in the sandbox with a scrubbed environment, as the service user, so a command
that reads a file of another account or another machine, or asks a secret manager, returns nothing and pi
answers `No API key found for opencode-go`. Put the literal key in the file, owned by the service user,
mode 0600 (the file is only checked for existence by `provider list`; its content is never read or
shown by Scribe).

## Blocking check before delivery

`scripts/check-bot-writes.py` runs on a throwaway instance (temporary database, workspace and
provider home, loopback port in 18800-18899); it never reads or writes the running service data.

- Real mode (one short model turn, provider `pi-go`, no credential content read):
  `sudo -n -u arcula python3 scripts/check-bot-writes.py [--binary /path/to/scribe]`.
- Fake engine mode (no credential, no model call, suited to continuous integration):
  `python3 scripts/check-bot-writes.py --fake-engine --binary target/debug/scribe`.
- Part 1 creates a leaf folder, sends one chat turn asking for a note with a unique marker, then
  reads the note back and fails if it is absent, its body differs or its version did not increase.
- Part 2 reads only bindings and folder settings, then probes every bound folder (direct,
  inherited and plan mode) with a scripted pi engine. It fails if the harness tool declaration
  hides the memory write tools (`remember`, `supersede`) or if the memory process opens read-only.
- Exit status is 1 on any failure, error or timeout. It is meant to run before every delivery and
  after every change of bot provider or folder settings.

## Delegation by the bot itself (design, not built)

`/ask` is explicit. For a bot that judges by itself that a child folder should answer, the plan is a
`delegate` tool in the scoped STDIO memory process, offered only when the folder has children
(or ancestors/siblings the perimeter allows) and only in turns the server started:

- The tool takes `folder` and `question` (text, bounded). The memory process does not answer it
  itself: it hands the call to the server over a second pair of pipes next to the memory ones, and waits.
- The server runs the same `delegate()` as `/ask`: perimeter and route checks, depth limit, a child run
  with its own binding, memory perimeter and no conversation. Nested events stream under an agent id.
  The short answer (400 characters) goes back as the tool result; a refusal goes back as an error result.
- Budgets (#251): one delegation in flight per turn and a small maximum number of delegations per turn,
  counted by the server, not by the prompt.
- Open question: the asking harness is blocked while the child runs, so its idle timeout must be
  suspended during a delegation.

It is not built here because it needs a server-to-process back channel that the memory pipes do not
have today.

## Verified with a real model

Throwaway instance, own data directory, real pi 1.10.0 in the sandbox, `opencode-go/deepseek-v4.1-flash`,
low effort. Memory is read only; the tools are declared `direct` to pi, otherwise pi leaves MCP tools to
its `codemode` and the model looks for them with the shell instead of calling them.

| Step | Result |
|---|---|
| `provider test` | ok, 536 in / 46 out tokens, 3.0 s, $0.000108 |
| memory recall (`mcp__scribe__recall`) | the note of the folder, 3.1 s |
| general question | answered, 2.7 s |
| `/ask` to a sibling through the parent | answered by the sibling's own bot with its own memory tool, 12 s |
| recall in a sibling folder | refused by the memory process (`outside_perimeter`) and journaled |
| writing `notes.md` | the file was moved to quarantine, the run failed with `memory_outside_scribe`, shown as a plain error |
| secret grep over the data directory | no key, no path of the provider home |

## Limits of this slice

- Encrypted accounts are not reachable by a harness (its memory process needs the database file).
- One harness session per turn: there is no resident session and no warm start.
- The cost is journaled per run, not summed or capped across runs (the cap of the row is per session).
- Delegation by a harness itself (tool calls that ask another folder) is not offered; `/ask` is.
