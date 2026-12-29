# Scribe

Personal memory, on your server. Loculus Scribe (the command is `scribe`; the old `arcula` remains an alias) keeps a log of everything
that is written, exposes that memory to an assistant over MCP (HTTP and STDIO), and
shows it in a local web page.

A single memory state is authoritative: the event log. Storages (SQLite
database, Markdown folder) are only projections of it: they show the
same memory, each with its own limits. Google Drive is planned, not available yet.

Scribe is free software under **AGPL-3.0-only**. See [LICENSE](LICENSE).

## Installing

Nothing to compile: download the program for your system from the
[releases page](https://github.com/WilliamFriconneau/scribe/releases/latest),
then follow its guide:

- [Linux](docs/install-linux.md) (starts automatically with the computer);
- [macOS or Windows](docs/install-desktop.md).

Scribe is a server: the computer hosting it must stay on, without sleeping.
Then choose according to your use:

| You want to use it | You need | Guide |
|---|---|---|
| on this computer only | nothing more | [Local](docs/local.md) |
| from your other devices | Tailscale on each | [Tailscale](docs/tailscale.md) |
| with an online assistant (Claude, ChatGPT...) | a domain name and a configurable router | [Domain name](docs/domaine.md) |

Then [connect an assistant](docs/connect-assistant.md).

## Building (development)

```sh
cargo build --release
./target/release/scribe init
./target/release/scribe account create alice
./target/release/scribe key create alice --label mon-assistant
./target/release/scribe serve            # http://127.0.0.1:8791
```

The database lives by default in the system data folder
(`~/.local/share/arcula` on Linux, `~/Library/Application Support/Arcula`
on macOS, `%PROGRAMDATA%\Arcula` on Windows; `/var/lib/arcula` with the
Linux service). `ARCULA_DB` forces another file; `ARCULA_DATA_DIR` another
folder.

## What Scribe can do

- an append-only event log, with a verifiable hash chain;
- isolated accounts: one memory database per account, one key per assistant;
- a web page: spaces, notes, todos, search, bases, dashboards,
  history, statistics;
- encrypted SQLCipher memory, with a recovery key and automatic unlock through TPM 2.0;
- a Markdown copy in a folder, including a synced one, where a change made by
  hand comes back as an event;
- a janitor that suggests duplicates, empty notes, links and tags, without applying anything without agreement;
- passkeys (WebAuthn), an Argon2id password, a TOTP code and recovery codes;
- voice dictation on your server: transcription and dictation keys, a local
  (whisper.cpp) or remote OpenAI-compatible engine, and dictation keys that can be
  restricted to dictation only (see [Voice dictation](docs/voice.md));
- MCP over HTTP and STDIO, and a CLI.

Scribe Meet, which transcribes meetings and calls, is a separate satellite application: it is not part of this repository.

## Documentation

- [Full documentation](docs/index.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Installing on Linux](docs/install-linux.md)
- [Connecting locally](docs/local.md)
- [Connecting with Tailscale](docs/tailscale.md)
- [Connecting an assistant](docs/connect-assistant.md)
- [Command line](docs/cli.md)
- [Voice dictation](docs/voice.md)
- [Storages](docs/storage.md)
- [Keys and recovery](docs/keys-recovery.md)
- [Janitor](docs/janitor.md)
- [Backing up](docs/backup.md)
- [Migrating to another machine](docs/migrate.md)
- [Uninstalling](docs/uninstall.md)

## Contributing

Contributions are welcome under AGPL-3.0-only. The journal, backups and real devices are never used as a test bench: tests
run on temporary databases and simulators.

## License

Scribe is distributed under the [GNU Affero General Public License v3.0
only](LICENSE). If you run a modified version as a network service, you must publish its source code.
