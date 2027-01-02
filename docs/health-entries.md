# Apple Health register

Facts the person told an assistant, waiting for their app to write them into Apple Health. The server
stores the register and its states: it never writes into Apple Health, and never infers or converts a
value, a unit, a date, a severity or a mood.

One row per entry in the base `Apple Health entries` of a space, created with the first entry. No new
event kind and no schema migration.

## Who may do what

| Caller | Tools |
|---|---|
| Memory or admin key with a write grant on the space | `health_entry_add`, `health_entry_list`, `health_entry_cancel` |
| Health token with the `entries` right | `health_entry_list`, `health_entry_state` |
| Any other key or token | none of the four (`unknown_tool`, or refused for lack of write access) |

Without `space`, an assistant writes to the space that an app with the `entries` right is signed in
to, else to `apple-health-export`, else to the only space the key can write.

## The `entries` right

Off by default. An app asks `scope=health entries` on `/authorize`; the consent page then shows a box,
not ticked. Ticked, the token reply carries `"scope": "health:<space> entries"` and `"space"`. Left
unticked, or not asked, the token is a plain health token. Tokens issued before are unchanged: the app
signs in again to get the right. A server without this feature ignores the word and gives a plain
health token.

The right opens the register and nothing else: no note, no other base.

## Entry

| Field | Content |
|---|---|
| `id` | 1 to 48 characters, letters, digits, `-` (a UUID) |
| `version` | 1, then one more at each correction |
| `type` | Apple identifier, never changed by a correction |
| `value`, `unit` | see below |
| `start`, `end` | a date `YYYY-MM-DD` when no time was said (the app asks for it), else an ISO 8601 instant, stored in UTC. `end` equals `start` for what has no duration |
| `label` | the person's words, 200 characters at most |
| `note_id` | the source note |
| `source_row_id` | the `id` of a noted row that this entry covers entirely: the app does not copy that row too |
| `author` | name of the key that noted it |
| `status`, `reason` | see below; `reason` is `{code, text}` or null |
| `created_at`, `changed_at` | ISO 8601 instants |
| `written_version` | the version in Apple Health now, or null |

| `type` | `value` | `unit` |
|---|---|---|
| `HKQuantityTypeIdentifier…` | number | required |
| `HKCorrelationTypeIdentifierBloodPressure` | `{systolic, diastolic}` | `mmHg` |
| `HKCorrelationTypeIdentifierFood` (needs `label`) | `{HKQuantityTypeIdentifierDietary…: {value, unit}}` | none |
| `HKCategoryTypeIdentifier…` | Apple case name as text (`asleepCore`, `present`), may be absent | none |
| `HKStateOfMind` | `{kind, valence, labels?, associations?}`: `kind` is `momentaryEmotion` or `dailyMood`, `valence` is from -1 to 1 | none |
| `HKWorkoutType` | `{activity, kcal?, distance_m?}` | none |

`end` is required for `HKWorkoutType`, `HKCategoryTypeIdentifierSleepAnalysis` and
`HKCategoryTypeIdentifierMindfulSession`. The units are a closed list of HealthKit unit strings (the
error message gives it); `%` is a fraction from 0 to 1. Symptom types are refused: a symptom goes to
the symptom table (`health_ingest`, kind `symptom`), which apps already read with `health_symptoms`.
Only the shape is checked here: Apple Health has the last word, and the app reports it.

A state of mind without both `kind` and `valence` is refused, and the error names what is missing: the
assistant asks the person for them, or adds nothing.

## Statuses

| Status | Set by | Meaning |
|---|---|---|
| `proposed` | `health_entry_add` | waiting for the person |
| `written` | app | in Apple Health |
| `refused` | app | the person does not want it |
| `failed` | app, with a reason | Apple Health did not take it; may be tried again |
| `cancelled` | assistant or server | withdrawn before it was written |
| `undone` | app | written, then undone by the person |
| `delete_requested` | assistant or server | withdrawn while a version is in Apple Health: the app removes it |
| `deleted` | app | removed from Apple Health (also when it was already gone) |

Reason codes: `permission_denied`, `unsupported_type`, `invalid_value`, `unit_mismatch`,
`health_unavailable`, `unknown`, and `note_retired` set by the server.

- **Never proposed again.** A `refused`, `cancelled`, `undone`, `deleted` or `delete_requested` entry
  takes no correction, and the same fact (type, value, unit, start, end) is not added under another id:
  the answer is `outcome: "ignored"` with the status in `reason`. A row retired from the base is final
  too (`reason: "retired"`).
- **Retry.** The same fact added twice gives one entry (`outcome: "unchanged"`).
- **Correction.** `health_entry_add` with the same `id` and other content: `version` + 1, back to
  `proposed`; `written_version` keeps what is in Apple Health.
- **Cancel** and a **retired source note** follow `written_version`: set, the entry becomes
  `delete_requested` (even if a correction was pending or refused); not set, a `proposed` or `failed`
  entry becomes `cancelled`. A retired note is taken into account when the register is read, and
  restoring the note does not bring the entry back.
- **Reports.** `health_entry_state {id, version, status, reason?}`. A report on an older version does
  not change the status (`reason: "stale_version"`), but what it says about Apple Health is kept.
  `written` on a cancelled entry gives `delete_requested`. `failed` on `delete_requested` keeps it,
  with the reason. A report that does not apply answers `outcome: "ignored"`.

## Calls

```json
{"name": "health_entry_add", "arguments": {"type": "HKQuantityTypeIdentifierBodyMass",
 "value": 70.5, "unit": "kg", "start": "2026-01-05", "label": "weighed this morning"}}
```

`health_entry_list` takes `space?`, `since?` (date or instant, on `changed_at`), `status?` (list),
`limit?` (100, at most 500) and answers `{space, total, items}`, latest change first. The three other
tools answer `{space, id, version, outcome, applied, entry, reason?}`.

In Apple Health the app uses `scribe.health.<id>` as `HKMetadataKeySyncIdentifier` and `version` as
`HKMetadataKeySyncVersion`, so that a replay or a correction never makes a second sample.

## Noted rows

An entry with `source_row_id` covers that row of the memory entirely (a line holding several values is
covered only if the entry carries them all). For a token with the `entries` right, `health_moods`,
`health_measures`, `health_workouts` and `health_food` then leave the row out, whatever became of the
entry, so that a fact is written once and a refused one does not come back. Answers to other tokens
are unchanged. See [health-reads.md](health-reads.md).

## Sources

- https://developer.apple.com/documentation/healthkit/data-types
- https://developer.apple.com/documentation/healthkit/hkunit
- https://developer.apple.com/documentation/healthkit/hkmetadatakeysyncidentifier
- https://developer.apple.com/documentation/healthkit/hkcorrelationtypeidentifier

## Rollback

The code is removed with a simple revert. The base stays and is read like any base; a token that
carries the right stays a valid health token for a server without it.
