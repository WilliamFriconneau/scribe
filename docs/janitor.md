# Janitor (memory maintenance)

The janitor changes nothing by itself. It produces **proposals**:
duplicates, empty notes, links between notes that share a tag, missing tags.
You accept or reject each proposal in **Janitor → "À valider"** ("To validate").
Accepting writes an event in the log (the tag or link is applied);
rejecting changes nothing, and the proposal does not come back on each display.

## Running

- **Run now**: an immediate pass.
- **Run automatically after inactivity**: a switch and an adjustable delay
  (5 to 1440 minutes, 30 by default). The server checks every
  minute, runs at most one pass per inactivity period, and re-arms as soon
  as a write arrives (`memory_write`, `memory_retract`, `base_add`,
  `base_update`).

## On the command line

With an administration-scope key:

```sh
scribe janitor_status    # last pass and pending work
scribe janitor_run       # pass, without applying
scribe janitor_review    # pending proposals
```

The janitor never deletes a note: a retired note remains in the
history.
