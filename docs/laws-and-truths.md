# Laws and truths

Tickets #226 (a bot for every space), #227 (what a bot is told) and #228 (cards as tickets).
Part of the bots module (`docs/adr/0001-bots-module.md`).

The standing instructions of the memory are **memory data**, not bot configuration. Each folder
(space) holds a list of atomic items. A bot, the workspace and any other reader only **read**
the effective list through one resolver (`arcula_core::laws::effective`).

- A **law** is a rule that must be followed: an obligation or a prohibition.
- A **truth** is a fact that holds for the folder.
- The **todo** stays what it is: the pinned todo of the folder and its tickets. It is not a law.

## Storage

Items are rows of a native base named `laws-and-truths`, created on the first write in a folder.
Rows therefore get the history, the supersede, the listing and the backup of every base.

| Column | Meaning |
|---|---|
| `kind` | `law`, `truth`, `link` or `exception` |
| `title` | optional, at most 120 characters |
| `text` | the item, at most 1200 characters (an item is atomic); the reason for an exception |
| `order` | number; items of a kind are listed by it |
| `source` | where the item was lifted from, for example `note:<id>@v<version>` |
| `ref_space`, `ref_item` | the target of a `link` or an `exception` |

Every row carries the origin `["laws", <item id>]`, so an item keeps its identifier across edits
(an edit supersedes the row, a retirement retires it). Created and changed dates and the number of
versions come from the row chain. Rows written by hand through the base tools have no such origin:
the identifier is then the row id, and an edit changes it, which breaks links to it.

## Inheritance

The effective list of a folder is the concatenation, root to leaf, of:

1. the **general** items, then
2. the items of each ancestor, then
3. the folder's own items.

The **general folder** is the Assistants root (configured, see below). Its own top-level items
apply to every folder of every root, itself and its subfolders included. The items of its
subfolders (harness, inbox, journal, role folders...) stay local to them and their descendants, as
in the normal inheritance. Inside the general folder, nothing special happens: it is the root of
its own chain. Keep general items neutral: nothing personal, nothing specific to one domain. The
separation of the work and personal domains (#230) is unaffected because general items are neutral.

Rules a folder cannot break:

- It can never remove or weaken an inherited law. The only way to change a law is to edit it in the
  folder that owns it. A child can add stricter laws.
- It can mark an inherited **truth** as "does not hold here" with a reason (an `exception` row). The
  exception applies to the folder and its descendants, is journaled like every row (plus an audit row
  on the folder's bot) and can be taken back. An exception on a law is refused (`409`).
- Loops in the parent links end the chain at the repeat, with a notice.

## Links

A `link` row references an item of another folder. The link shows the item as it is now, so editing
it in its own folder updates every folder that links it. A linked item is displayed as such ("Linked
from ..."). If the target is retired, the link is reported as broken and ignored; nothing is
removed. A link is the owner's explicit choice to share one item, so it is the one way an item of
another folder reaches a bot (see the perimeter).

## Legacy notes

Notes pinned before this model are **never rewritten, split or invented from**. They stay in the
chain as legacy notes (collapsed in the UI, with their note id), so the chain is never empty where
notes exist. A pinned, active note of a folder of the chain is a legacy note when its tags say so
(case-insensitive, one kind per note, the first match wins):

| Kind | Tags |
|---|---|
| instructions | `instructions`, `instruction`, `consigne`, `consignes`, `instructions-*`, `consignes/*` |
| rules | `regles`, `regle`, `rules`, `rule`, `regles-todo`, `regles/*` |
| todo | `todo`, `todo/*` |

The legacy notes of the general folder follow the normal chain only (its own subfolders see them);
they do not reach the other roots, because nobody has checked them for neutrality. Only its laws
and truths are general.

Other pinned notes (journal, state, profile...) are not part of the chain; the bootstrap report counts
them. Several pinned todo notes in one folder are all shown, with a notice.

The owner promotes passages to items by hand: in the Laws or Truths tab, select text inside a legacy
note, choose the kind and press **Promote selection**. The passage must be in the note; the item is
created with `source = note:<id>@v<version>`; the note is unchanged. A later triage (#275, the bot
proposes a split, the owner approves item by item) uses the import route.

## What a bot is told

This page is about the laws, truths, legacy notes and todo of the branch. The complete instructions also
carry an organisation section, the roles worn and the shared todo of the domain
(`docs/bots-organisation.md`, `docs/bots-roles.md`); `text` of the laws API is now the complete
instructions and `prompt` gives their sections and sizes. With roles, the effective order is general,
roles, ancestors, own (`effective_with`).

The prompt text is `render(effective)`, in this order: laws, truths, legacy notes, todo of the branch.
Each item is prefixed with its source folder (`[General]` for the general folder).

Hard budgets, in estimated tokens (characters divided by four, rounded up; an estimate, not a
tokenizer):

| Section | Default budget | When it is over |
|---|---|---|
| Laws | 3000 | items are kept root to leaf; the first that does not fit and all later ones are left out |
| Truths | 3000 | same |
| Legacy notes | 3000 | root to leaf; the first that does not fit is cut at a line (`[cut: over budget]`), later ones left out |
| Todo | 1500 | nearest folder first; same cutting |

Budgets are not lent between sections. Nothing is cut silently: every entry carries `included`,
every section reports `tokens`, `full_tokens`, `budget` and `omitted`, and the notices say what was
left out. Items left out are still stored and shown in the workspace, marked "Not sent to the bot".
Laws come first on purpose: they are the last thing to be cut. The effective list is computed on
demand from the replayed state, so it is always current; there is no cache to invalidate.

## Perimeter (#207)

The resolver reads only the folders of the chain and the items they link, never a sibling or a
descendant. Through the API, `GET .../laws?as=<space>` answers as the bot of that space would see
it: a folder outside its subtree is refused with `403 outside_perimeter` and audited
(`laws_read_refused`).

## API

Under `/api/bots/v1/spaces/{space}/laws`, behind the usual guard (session or local token, origin,
CSRF on writes). Items are edited only through the folder that owns them.

| Route | Purpose |
|---|---|
| `GET` | effective list: `effective.{laws,truths,excepted,legacy,todo,size,notices,chain,inherits_from,roles}`, `labels`, `sources`, `own_links`, `own_exceptions`, `text` (the complete instructions of the bot), `prompt` (sections with sizes, mode, roles, organisation and shared todo reports) |
| `POST /items` | `{kind, title?, text, source?}` add an item |
| `POST /items/{id}` | `{title?, text?}` edit (a new version of the row) |
| `POST /items/{id}/retire` | `{reason?}` |
| `POST /order` | `{kind, ids}` put own items of a kind in this order |
| `POST /links`, `POST /links/{id}/remove` | `{target_space, target_item}` |
| `POST /exceptions`, `POST /exceptions/{id}/remove` | `{target_space, target_item, reason}` (truths only, reason required) |
| `POST /promote` | `{note_id, kind, passage, title?}` from a legacy note of the chain |
| `POST /import` | `{items: [{kind, title?, text, source_note?}]}`, 1 to 50 items, all or nothing, an identical active item is skipped |
| `GET /catalogue` | items of other folders that can be linked here |

Errors use the common shape `{ "error": { "code", "message", "field"? } }`: `invalid` (400),
`not_found` (404), `refused` (409).

Example fixture for the tests (synthetic):

```json
{ "items": [
  { "kind": "law", "title": "Brevity", "text": "Answer in at most three sentences unless asked for more." },
  { "kind": "truth", "text": "The team meets on Mondays.", "source_note": "<id of a pinned note of the branch>" }
] }
```

## Workspace

Each folder has a **Laws** tab and a **Truths** tab (not in Config). They show the effective list
grouped by source folder, general first. Inherited items are read-only with a link to their folder.
Own items can be added, edited, retired and reordered; an item of another folder can be linked; an
inherited truth has **Does not hold here**. The empty state says "No laws here; this folder follows
those of <parent>". The general folder is tagged in the tree; its tabs say that its items apply
everywhere. Legacy notes are listed collapsed below, with the promote action. The French labels live in the i18n table.

## Bots, bootstrap and tickets

- **One bot per folder.** `scribe bots bootstrap --account <name> [--dry-run] [--provider <name>]
  [--general-space <name>] [--account-db <path>]` gives every live folder its bot row and a settings
  row with the default provider (`demo`, or `ARCULA_BOTS_DEFAULT_PROVIDER`), and prints a JSON report.
  It is idempotent, never writes a note, a card or the journal (it refuses to finish if the journal
  changed), and keeps a provider that was set. A retired bot on a live folder is reported, not revived.
  The same work runs lazily: the tree route creates the bots of folders added since. The general folder
  is a normal folder with its own bot.
- **Configuration.** `ARCULA_BOTS_DEFAULT_PROVIDER` (default `demo`) and `ARCULA_BOTS_GENERAL_SPACE`
  (default `assistants`; without a folder of that name there is no general scope).
- **Cards are tickets.** A ticket is a card seen through `ticket_meta`; a card with no metadata row is a
  ticket at version 0 with its state mapped from the card (`a_faire` open, `en_cours` in progress,
  `a_controler` needs review, `fait` done, a blocked card waits). Nothing is copied, deleted or moved:
  the metadata row appears on the first change made through the tickets. Rollback is
  `bots::schema::migrate_down`, which drops only the bot tables. Cards of a retired folder are kept and
  listed nowhere until the folder is back; the report counts them.
- **Report.** `spaces` (live, created, orphans), `laws` (own items, legacy notes by kind, folders with an
  empty chain, folders over budget, folders with several todo notes, pinned notes that are not
  classified) and `cards` (total, visible as tickets, by state, kept aside).
