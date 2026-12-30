# `health_status`

Tool offered to a key of scope `health`. It tells a sender what the server already holds, so that the
sender can choose which days to send again. It returns dates and counts, never a stored value.

Call: `tools/call` with `{"name":"health_status","arguments":{"space":"<space>"}}`. Without `space`,
every space the key can write to is listed.

```json
{
  "space": "health",
  "kinds": {
    "vitals_day": {
      "first": "2026-01-01", "last": "2026-01-09", "days": 4,
      "gaps": [["2026-01-06", "2026-01-08"]], "gaps_total": 1,
      "series": { "pas": "2026-01-09", "sommeil_total_h": "2026-01-08" }
    },
    "symptom": { "first": "2026-01-03", "last": "2026-01-03", "count": 1 },
    "workout": null
  }
}
```

A kind with nothing stored is `null`. `series` gives, for each measured column of the daily base, the
last date that holds a value. A `health` key deposits `vitals_day`, `symptom` and `status_period` only; a batch holding
any other kind is refused as a whole, so send the other kinds separately or not at all.

One more right can be added to a single `health` key: depositing workouts (kind `workout`). It is off by
default and changes no other key. `scribe key create <account> --scope health --spaces <space> --workouts`
gives it to a new key, `scribe key workouts <account> <label>` to an existing one (the key stays the same),
and `--remove` takes it back. `health_targets` and `whoami` list the kinds the key may send.

## Signing in without a key

An application can obtain access through OAuth 2.1 with PKCE instead of a key: register with a
private-use redirect address, then ask for `scope=health` alone. The person chooses the destination
space on the consent page and the token reply names it in `space`. Such a token may deposit every
health kind in that space and read dates, nothing else. `idp=loculus` on `/authorize` goes straight
to the Loculus sign-in when the instance offers it. `/revoke` ends the access, as does the account
page.

## Dated statuses (`status_period`)

A status is a period during which the account holder is in a given state (for
now `malade`, "sick"). The server stores it and returns it, nothing more: it adjusts neither goals nor
advice. There is one row per period and per account, in the `Statuts` base of the health space, created
on first deposit (no SQL migration, no existing data touched).

| Column | Type | Role |
|---|---|---|
| `id` | text | stable identifier given by the sender (UUID recommended, 1 to 48 characters, letters, digits, `-`) |
| `type` | text | open enumeration, `malade` for now |
| `debut` | text | ISO 8601 instant; a date alone means the start of that day in Paris |
| `fin` | text, optional | absent while the status lasts; a full instant is required |
| `source` | text | `app`, `agent` or `arcula` |
| `modifie_le` | text | UTC instant of the last change at the sender |
| `retire` | boolean | cancels the period without deleting it |
| `fhir_json` | text | FHIR R4 `Condition` resource rebuilt on each write |

Conflict rule, per `id`: the most recent `modifie_le` value wins. An older write
is ignored and the response returns the retained state (`applied: false`, `reason: "older"`); on
a tie, the existing row is kept (`reason: "same_instant"`). A `modifie_le` more than 24 h in the
future is refused.

A row retired from the base (`base_retire`) is final: a later write of the same `id` is ignored
(`applied: false`, `reason: "retired"`) whatever its `modifie_le`, and the returned state has
`retire: true`. This is not the `retire` field of a record, which is a value of the row and follows
the rule above.

### Writing with a health key

`health_ingest` with `kind: "status_period"`, one record per status; the call's `source` field must be `app`, `agent` or `arcula`. The key must have full
rights on the space (the space name alone, read and write), as for `health_symptoms`:
`<space>:read` and `<space>:deposit` are refused, on write and on read. A `:deposit` key
therefore never receives the `statuses` array. The response contains a `statuses` array, one element per record:

```json
{"id":"11111111-2222-3333-4444-555555555555","outcome":"created","applied":true,
 "state":{"id":"11111111-2222-3333-4444-555555555555","type":"malade",
          "debut":"2026-03-02T00:00:00Z","fin":null,"retire":false,
          "source":"app","modifie_le":"2026-03-02T07:30:00Z"}}
```

`outcome` is `created`, `updated`, `unchanged` or `ignored`. This per-record detail replaces
the `created` / `updated` / `unchanged` counters that the server hides for a health key: this is
acceptable because the same key can read these rows again with `health_statuses`.

**The batch is not atomic.** Each record is judged on its own: a refused record (see
`errors` in the response) does not prevent writing the others, of this kind or other kinds of the
batch. Only the schema of the `Statuts` base is checked before any write: if a base with this name has
other columns, the call is refused entirely before writing anything. A write error
occurring later (disk, lock) can however leave part of the batch written; replaying the batch
is safe, because the `id` and `modifie_le` make each record idempotent. Within one batch,
two records with the same `id` are applied in order, with the same conflict rule.

**Tip: send `status_period` records in a separate batch**, separate from readings. If this code is removed
one day, mixed batches would be refused entirely (unknown kind), whereas a status-only batch
only loses the statuses.

### Reading

`health_statuses` (health key with write rights on the space, like `health_symptoms`, or a memory
key that can see the space). With no argument: statuses active now. Arguments: `space`, `at`
(instant or date), `from` / `to` (listing of a period, exclusive with `at`), `type`, `include_retired`,
`limit`. With `at` and `include_retired`, a retired period that starts exactly at `at` is
listed as an active period. Do not confuse it with `health_status`, which describes dates already received.

### Tools for an agent

Memory key with write rights: `health_status_set` (create or update, `source` forced to
`agent`) and `health_status_end` (sets `fin`, default now). They are not idempotent without
arguments: `health_status_set` without `id` creates a new status on each call, and `health_status_end`
without `fin` sets the end to the instant of the call. With an `id` and explicit dates, a replay changes
nothing (`modifie_le` rule).

`health_day` (read-only: read access on the space is enough, no write right) returns
the health day: statuses that touch the date, the daily health row, signs, and a
FHIR `Composition` generated on read. Each status there carries `actif_maintenant` (it holds at
the instant of the call), not "active that day": all listed ones touch the day. The `Condition`s
contained in the `Composition` have neither `meta.lastUpdated` nor `meta.versionId` (FHIR R4 invariant
dom-4, http://hl7.org/fhir/R4/domainresource.html#invs).

### FHIR

R4 `Condition`: `debut` mapped to `onsetDateTime`, `fin` to `abatementDateTime` and `clinicalStatus`
`resolved`, `retire` to `verificationStatus` `entered-in-error` (without `clinicalStatus` or abatement,
resource rules). Local code `urn:arcula:codes|statut-malade`, with SNOMED CT 367391008 as
second coding. This choice is a design decision: the HL7 page notes that signs and symptoms
are usually `Observation`s.
https://hl7.org/fhir/R4/condition.html

### Rollback

Retire each row (`base_retire`) then delete the `Statuts` base (`base_drop`); the other bases are
not touched. The code is removed with a simple revert.
