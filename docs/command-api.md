# Command list (HTTP API and short MCP tool list)

One definition per command (ADR 0002 §4). The MCP tool list and the HTTP API are generated from
it, and every call passes one access check, whatever the name and the transport.

**Off by default.** It serves only when the server starts with `ARCULA_COMMAND_API=1`. Without
it there is no `/api/v1` route and `/mcp` is unchanged.

## What serves when it is on

| Entry | Content |
|---|---|
| `/mcp`, `scribe mcp` | 19 commands, plus 4 health and 3 Apple Health register commands for a key that reaches health data. A health key keeps its own list |
| `GET /api/v1/commands` | The commands of the key, with their arguments, including those of the app |
| `POST /api/v1/<command>` | Arguments as a JSON object; the value back, not shortened. Errors: `{"error":{"code","detail"}}` with 400, 401, 403, 404, 409, 503 |
| Older tool names | Still answered over MCP with the same arguments and answers, no longer listed |

The folder bots keep the tool list they have today.

| Command | Runs |
|---|---|
| `start` | `start`, `access`, `whoami`, `status`, `aide` |
| `folders` | `spaces`, `stats`, `dashboards`, `dashboard_snapshot`, `regles_lire` |
| `folder_save` | `space_create`, `space_move`, `alias_set`, `alias_remove`, `daily_alias_set`, `regles_modifier`, `regles_annuler` |
| `recall` | `recall`, `list`, `tags` |
| `read` | `read`, `history`, `daily_read`, laws of a folder |
| `remember` | `remember`, `supersede`, `remember_many`, `daily_append`, write a law |
| `note_set` | `pin`, `tags_set`, `move`, `confirm` |
| `retire` | `retire`, `restore`, `base_retire`, `base_drop`, `file_retire`, `space_retire`, `card_retire`, retire a law |
| `file_put`, `file_get` | `file_put`; `file_get`, `file_list` |
| `base_list`, `base_rows`, `base_create`, `base_add`, `base_update` | same names; `base_create` also `view_set` |
| `tasks`, `task_save`, `task_claim`, `task_comment` | the card tools and `todo` |
| `health_ingest`, `health_day`, `health_statuses`, `health_status_set` | same names (`health_status_end` answered) |
| `health_entry_add`, `health_entry_list`, `health_entry_cancel` | same names ([health-entries.md](health-entries.md)); `health_entry_state` stays on the app's token |

## Rights

- Each operation has one line in `crates/server/src/api/gate.rs`; without a line it is refused.
- The check covers key scope, administration, write right and the folder of everything the call
  names (folder, note, alias, table, row, file, task).
- An object of a folder the key cannot read is "not found".
- Setting or removing a note alias, and routing the daily page, take write access to the whole
  account (no folder restriction, a real write right).
- A health key keeps its own tools, with the same rights: the noted reads
  ([health-reads.md](health-reads.md)) and, with the `entries` right, the register.
- Laws: one resolver reads what applies to a folder. A key that reads the folder is
  shown that whole list, inherited items included (parent folders, the general folder, roles
  worn, links): their text and folder of origin, read only. Nothing else of those folders opens
  (notes, files, aliases, history), and writing one needs the write grant on the folder that owns
  it. A folder can set an inherited law aside for itself with a reason, but cannot remove or
  weaken it. A link written where the key itself can
  write, to a folder it cannot read, is only counted (`hidden`).

## Not in yet

- `ask`, `messages`: with exchanges in the log (#387).
- `form_save`, `widget_show`, `widget_read`: with forms and widgets.
- `GET /api/v1/events` and the generated command line: with the new app.
- The handlers behind the commands are today's; tasks move to the log in #386.
