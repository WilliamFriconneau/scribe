# Application pages

A file `<name>.app.html` (1 MB at most) deposited in a space with `file_put` becomes a
page on the dashboards home. `replace: true` publishes a new version; the
latest versions are kept.

## Isolation

The page is displayed in an isolated frame: opaque origin, no cookies, no network, no
external resource. Scripts and styles are written in the file.

## Data

`await arcula.call(operation, arguments)`, only on the bases of the file's space:

| Operation | Arguments |
| --- | --- |
| `bases` | none |
| `rows` | `base`, `filters`, `limit`, `cursor`, `oldest_first` |
| `add` | `base`, `values`, `origin` (optional, two texts, avoids duplicates) |
| `update` | `row`, `values` (all values) |
| `retire` | `row` |

Writes follow the assistants' rules: type checking, history,
reversible replacement and retirement, no deletion.

Examples: [`examples/apps/training.app.html`](../examples/apps/training.app.html) (progress,
session, journal) and [`examples/apps/signs.app.html`](../examples/apps/signs.app.html) (timeline, trends,
input in a sheet). [`examples/apps/cards.app.html`](../examples/apps/cards.app.html) is a template without an
imposed schema: tables and counters from the cards of a manifest, with add, edit and retire.
