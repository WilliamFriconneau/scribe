# Command line

`scribe --help` lists the commands; the old `arcula` command remains an alias for the same program. The global option `--db` (or `ARCULA_DB`)
chooses the database file.

## Installation and accounts

```sh
scribe init                              # creates the database and its schema
scribe account create alice [--email ...]  # first account = owner
scribe key create alice --label assistant
```

## MCP over STDIO

```sh
scribe mcp --account alice
```

## MCP over HTTP

The server exposes `/mcp` (POST, JSON-RPC) and `/mcp` over GET describes the tools:

```sh
scribe serve --bind 127.0.0.1:8791
curl -sS http://127.0.0.1:8791/mcp -H "Authorization: Bearer $ARCULA_KEY" \
  -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```

## Reading and writing

```sh
scribe spaces
scribe recall "word"
scribe todo dev
scribe read <id> [--space dev]
scribe remember --space inbox "text" [--title "Title"]
scribe stats [--space dev] [--json]
```

## Maintenance

```sh
scribe verify          # verifies the log hash chain
scribe import <export-folder> --account alice
scribe janitor_status  # with an administration key
scribe janitor_run
scribe janitor_review
```

### Tasks and chat in the log

```sh
scribe reconcile --account alice --check   # compares the log with the card tables, writes nothing
scribe reconcile --account alice           # adds to the log what it lacks
```

The first run without `--check` imports every card, with its history and comments, into the log
(`task_saved`, `task_commented`). From then on each card change writes the tables and the log in one
transaction. Claims are never logged. After a rollback to a release that does not log tasks, run it
again. A task found in the log only is reported, never removed.

On a build with the bots module, the same command does the same for the chat: messages, run results
and decisions (`message_posted`, `run_changed`, `approval_decided`, `widget_answered`). The log
holds no text, only a salted fingerprint of each; the text stays in the chat tables and its salt in
`exchange_salts`. Token streams and tool traces are not logged.

## Service and rescue

```sh
scribe service print --bind 127.0.0.1:8791   # systemd/launchd unit
scribe tpm status [--json]
scribe tpm enroll | disable | reenroll
scribe unlock --bind 127.0.0.1:8791          # opens an encrypted database by hand
scribe login <url> [--key ...]
scribe whoami
```
