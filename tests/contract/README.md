# Contract of the write calls

```sh
cargo build --locked --features bots -p arcula-server --bin scribe
python3 -I tests/contract/contract.py target/debug/scribe
python3 -I tests/contract/contract.py target/debug/scribe --command-api
```

The second run switches the command list on (`docs/command-api.md`): the same calls, by the same
names, go through it.

The suite starts a throwaway server on synthetic data and calls `/mcp` as clients do.
`golden.json` was recorded from release 2.2.6; record again (`--record`) only when a change of
contract has been decided. The calls on note states that answer something else than `ok` were added
from 2.2.18, and those on new notes and new versions from 2.2.20, before their handlers moved to the
memory core; the earlier entries did not change. Two notes of one `remember_many` sending the same
row add it once since 2.2.21. Since 2.2.23, moving a retired note answers `note_not_active` and moving a
replaced note answers `note_replaced` (restore first), where 2.2.22 moved them and reactivated the
note; the other entries did not change. It covers argument names and types, answer shapes, outcomes, error
codes, replays (`origin`, `X-Arcula-Queue-Id`, health ingestion), note aliases, older tool names,
and keys limited to one folder or to health data.

## Which write tools are in use

The server keeps no log of tool calls. Use is read from three sources: the calls in the source of
the iPhone app, the events written in one real account over 30 days, and the history of its task
cards over 30 days (names and rounded counts only). Imports and migrations are part of these
counts, and several tools write the same event kind.

Marks: **kept** = same name and answer; **alias** = still answered, offered under a new name in
ADR 0002; **unused** = no trace in the sources above.

| Tool | Evidence | Mark |
|---|---|---|
| `health_ingest` | app; about 500 rows | kept |
| `health_raw_put`, `file_put` | app; about 160 files stored | kept |
| `health_status`, `health_statuses`, `health_symptoms` (reads) | app | kept |
| `health_targets` | health keys | kept |
| `health_status_set`, `health_status_end` | no trace of its own | kept (frozen contract) |
| `remember`, `supersede` | about 6,900 notes, 3,100 of them replacing one | kept |
| `remember_many`, `daily_append` | same event as `remember` | alias of `remember` |
| `base_add`, `base_update`, `base_retire` | about 1,100 additions, 2,500 updates, 3,800 retirements | kept |
| `base_create` | about 100 tables | kept |
| `base_drop` | 5 | alias of `retire` |
| `retire`, `restore` | about 1,600 notes retired | kept, `restore` alias of `retire` |
| `file_retire` | about 30 | alias of `retire` |
| `pin`, `tags_set`, `move` | about 1,500 note updates | alias of `note_set` |
| `confirm` | no confirmation in 30 days | unused, alias of `note_set` |
| `space_create`, `space_move`, `space_retire` | about 7 created, 170 relabelled, 15 retired | alias of `folder_save` / `retire` |
| `alias_set`, `alias_remove` | about 40 | alias of `folder_save` |
| `card_add`, `card_move`, `card_comment`, `card_block` | 110 cards created, 100 moves and results, 45 comments, 35 blocks | alias of `task_save` / `task_comment` |
| `card_claim`, `card_renew`, `card_release` | about 10 claims | alias of `task_claim` |
| `card_unblock`, `card_assign`, `card_retire` | few or none | alias of `task_save` |

"Unused" tools stay answered: no name stops being answered in this plan. Not covered by the
suite: rules (`regles_*`), `view_set`, `daily_alias_set`, voice tools, cleanup
tools and `health_ingest_notes`; add them before the new command list (#385) replaces them.
