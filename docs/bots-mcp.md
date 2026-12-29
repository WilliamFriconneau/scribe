# Bots: registry of MCP servers

Status: first increment of #265 (per-branch MCP servers) and the registry half of #270 (MCP
gateway), with a minimal secrets store (#215). Part of the `bots` feature, switched on at run time
with `ARCULA_BOTS=1`. Code: `crates/core/src/bots/mcp.rs` (storage), `crates/server/src/bots/mcp/`
(client, manager, grants, routes), `crates/server/src/connections_mcp.rs` (the Connections page).
Tests: `crates/core/tests/bots_mcp.rs`, `crates/server/tests/bots_mcp.rs`, `scripts/e2e/bots-mcp.mjs`.

## What exists

- A registry in the account database (schema version 4, additive): servers, sealed secrets, tools,
  grants, and a journal of calls. Any compliant MCP server can be registered; there is no list of
  products.
- STDIO servers run through the sandbox launcher of #254 (`docs/bots-sandbox.md`): file system limited
  to one working directory, environment limited to `PATH`, `LANG`, `LC_ALL`, `TZ` plus the variables
  the owner entered, no network unless TCP ports are listed. Remote servers are called by the server
  over Streamable HTTP, with no redirect followed.
- A connection manager: timeouts (connection, call), a size cap on every output, a restart policy
  (a dead, slow or idle connection is replaced; three failed starts in a minute pause the server for
  30 seconds; a call that failed on the wire is never retried because it may have had an effect).
- Tools: the ones the server announces. Read-only tools (`readOnlyHint` true and `destructiveHint`
  not true) are on by default; anything else, including a tool with no annotation, is off until the
  owner enables it, and asks for approval at every call. A tool that turns from read-only into a write
  on a later listing is switched off again.
- Grants to branches with tighten-only inheritance: a grant covers the branch and its descendants; a
  descendant can narrow, never widen (refused on write, ignored on read); a sibling has no access.
  The grants table carries a `client` column (`bots` today) so that grants per client need no migration.
- The Connections page: a node per server (connected, error, disabled, with tool count and last
  test), the "Add MCP server" entry in the "+" of the sources column, a form with a Test step, and a
  panel to edit, disable, delete, re-test, switch tools and grant branches. The bots workspace links
  to it ("Connections").
- The demo provider can use a granted server: `mcp`, then `mcp <server> <tool> {json}` in the chat. A
  read tool runs at once; a tool that writes shows the approval widget (#241) and runs only on Allow,
  from the call that was journaled when the widget was sent.

## API (`/api/bots/v1/mcp-servers`, same guard as the other bots routes: session or local token,
origin check, CSRF)

| Route | Purpose |
|---|---|
| `GET /`, `POST /` | list, create |
| `GET`, `PATCH`, `DELETE /{id}` | read, update (a secret left empty keeps its value; a new value rotates it), delete |
| `POST /test` | test a draft without storing it (`id` of a stored server fills its secrets) |
| `POST /{id}/test` | connect for real, list the tools, record status and tools |
| `GET /{id}/tools`, `PATCH /{id}/tools/{name}` | tools, enable switch |
| `GET /{id}/grants`, `PUT`, `DELETE /{id}/grants/{space}` | grants and the effective tools per branch |
| `GET /{id}/calls` | recent journal rows |

## Secrets

Values marked secret (environment variables, headers) are write-only: no response, event, journal
row, log line or error contains them (every text from a server goes through a redactor that also
matches the JSON, percent and base64 forms and the part after `Bearer`). At rest they are sealed with
XChaCha20-Poly1305, bound to account, server, kind and name, on top of the encryption of the account
database when it is on. With a keyring the key is derived from the database key; without one it is a
random key file in the account directory, which protects a copy of the database alone, not an
attacker who reads the whole directory. Rotation is an overwrite. Not done: revocation lists,
per-node scoping of secrets (#215 in full), a key-rotation tool.

## Output of a tool is data

The result frame carries `external: true` and `source`; it is cut to the cap of the server; the demo
script never reads it, and the sentence the bot keeps as its own answer does not contain it.
`mcp::run::fence` wraps a result for a model that will read it later (a hostile closing marker is
defanged). Tested with a hostile output.

## Presets for the official GitHub server

Sources, read on 2026-12-29 (repository `github/github-mcp-server`, revision `abadc77`):

- `docs/server-configuration.md`: local flags `--toolsets`, `--read-only`; variables
  `GITHUB_TOOLSETS`, `GITHUB_READ_ONLY`; default toolsets `context`, `issues`, `pull_requests`, `repos`,
  `users`; "read-only mode ... disabling write tools even when explicitly requested".
- `docs/remote-server.md`: URL `https://api.githubcopilot.com/mcp/`; `/readonly` suffix ("Default
  toolset in read-only mode"); header `X-MCP-Toolsets`; headers and path modifiers can be combined.
- `README.md`: `github-mcp-server stdio`, `GITHUB_PERSONAL_ACCESS_TOKEN`, remote
  `Authorization: Bearer <token>`, build from source (`go build`) or Docker; install section
  https://github.com/github/github-mcp-server#installation.

The presets fill the form only (local: `github-mcp-server stdio --read-only
--toolsets=context,repos,issues,pull_requests`, secret `GITHUB_PERSONAL_ACCESS_TOKEN`, port 443; remote:
`https://api.githubcopilot.com/mcp/readonly`, secret header `Authorization`, header
`X-MCP-Toolsets`). Scribe does not install the binary; a missing executable gives "Executable not
found" with the link, and the Command field accepts a full path. Read-only is not taken as a
guarantee: Scribe applies its own classification on the tools that come back, and the Test step shows
the list. Whether every tool of the server carries `readOnlyHint` is not verified; a tool without it
stays off until enabled.

## Not done (follow-ups)

- Injection of granted servers into the MCP configuration of real provider CLIs (one format each),
  removed at session end (#265).
- Re-exposure through Scribe's own MCP endpoint with per-client and per-tool grants, a default profile
  for new clients, and chained reads (#270).
- Import from an existing client configuration file; approval modes for untrusted servers beyond
  "writes ask first"; legacy HTTP+SSE transport; OAuth for remote servers; resources and prompts.
- No host filtering of the address of a remote server (it may be on the local network on purpose):
  an instance shared by several accounts should restrict who can add one.
- `progress.rs` reaches GitHub through direct REST calls; it should later read through this registry
  (#268).
