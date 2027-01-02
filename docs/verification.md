# Verification harness

`scribe-verify` (crate `crates/verify`) proves that a memory core reads an account exactly like
the current release. Everything runs on a copy; the source account is only read.

```sh
cargo build --release -p scribe-verify
scribe-verify copy    --db <data>/accounts/<id>/arcula.db --out copy
scribe-verify export  --copy copy --out before.jsonl
scribe-verify export  --copy copy --out after.jsonl     # with the build under test
scribe-verify compare before.jsonl after.jsonl          # exit 0: identical, 1: differences
scribe-verify check-memory --copy copy                  # memory core against the current replay
scribe-verify rehearse-writes --copy copy               # write through the memory core
scribe-verify generate --out sample                     # synthetic account for tests
```

- `copy` opens the database read-only, takes one SQLite online backup of it, then copies the
  file contents. It refuses to write inside the source account. Add `--key-file` for an
  encrypted account; the copy keeps the same passphrase.
- `export` only accepts a folder made by `copy` or `generate`, because opening a database runs
  the schema migrations. It verifies the hash chain, replays the whole log and writes one line
  per object: folders, aliases, notes and their versions, tables, rows, dashboards and files,
  with the state of each stored content (`ok`, `missing`, `mismatch`).
- A line holds identifiers and fingerprints, never the content of a note, a row or a file.
  Identifiers and alias names can still be personal: keep copies and exports private, outside
  any repository or CI log, and delete them after use.

`check-memory` reads the copy through the memory core (`arcula_core::Memory`, read-only, no
schema migration) and compares its folders, aliases, notes and versions, tables, rows (superseded
and retired ones included) and files, with the SHA-256 of each stored content, with the replay of
the current release. Both rest on the same replay code: this proves the read path, not a second
implementation. To compare with the binary in service, run `export` with a `scribe-verify` built
from its commit and again with the build under test, then `compare`.

The health ingest rules (one row per source and date, a replay changes nothing, a retired entry
stays retired) belong to the writer, which is unchanged; a server test reads their result through
the memory core.

`rehearse-writes` applies every command of the memory core (`arcula_core::Memory::write`) to the
copy, on made-up folders, and checks the chain. To prove that going back stays possible, export
the rehearsed copy twice, with the build under test and with the `scribe-verify` built from the
release to go back to (the one that skips unknown event kinds, 2.2.7 or later), then `compare`:
both exports verify the chain and must be identical, apart from the `log` line once the rehearsal
wrote kinds the older release does not know: it counts only the events a release reads.

Contents of old file versions are freed by the server, so `missing` on a superseded file is
expected; what matters is that two exports agree.

Card and chat tables are not compared by `compare` with the log: `scribe reconcile --check` does it,
field by field, and `rehearse-writes` ends on the same comparison (build `scribe-verify` with
`--features bots` to rehearse the chat too).
