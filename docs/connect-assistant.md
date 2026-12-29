# Connecting an assistant

## Through the sign-in page (recommended)

1. In the application, add an MCP server by its address: `https://<host>/mcp`.
2. The application opens Scribe's sign-in page: username, password,
   then the two-factor code if you enabled it.
3. Choose the granted rights (read, write, deposit), then select **Authorize** ("Autoriser").
4. The assistant appears as "Connected" in **Connections** ("Connexions"), where **Manage** ("Gérer") lets you
   remove its access.

The server exposes standard OAuth metadata
(`/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server`)
and accepts dynamic client registration (`/register`). The flow is
OAuth 2.1 with PKCE (S256) and a refresh token; tokens are bound to the
account and the chosen rights.

## With an API key (application without a sign-in page)

1. Create a key: `scribe key create <account> --label <assistant>`.
2. Configure the assistant with:
   - address: `https://<host>/mcp`
   - header: `Authorization: Bearer <key>`

Example MCP configuration:

```json
{
  "mcpServers": {
    "arcula": {
      "type": "http",
      "url": "https://scribe.example.com/mcp",
      "headers": { "Authorization": "Bearer ark_..." }
    }
  }
}
```

## Over STDIO (assistant on the same machine)

STDIO is suitable when you run Scribe under your own user (macOS, Windows,
or by hand). **With the Linux service**, memory belongs to the `arcula` user:
instead connect the assistant over HTTP on `http://127.0.0.1:8791/mcp`,
for example `claude mcp add --transport http scribe http://127.0.0.1:8791/mcp`.

```json
{
  "mcpServers": {
    "arcula": {
      "command": "/usr/local/bin/scribe",
      "args": ["mcp", "--account", "alice"]
    }
  }
}
```

STDIO mode reads and writes the same log as the HTTP server: there is no
second database.

## What leaves your machine

Scribe keeps memory on your machine. But an assistant running at a
provider (Claude, ChatGPT, Gemini, Mistral, and command-line tools that call them)
sends it what it reads from your memory.

## Exposed tools

The main ones: `start` (at the beginning of a conversation), `recall` and `list` (search, browse),
`read` (read a whole note), `remember` (write), `supersede` (correct), `retire` (retire),
`spaces`, `tags`, `todo`, `base_rows` and `base_add` (tables), `file_list` and `file_get` (files).
`tools/list` gives the full list, with their parameters.

`memory_write`, `memory_read`, `memory_search`, `memory_retract` and `spaces_list` are old
names: they still respond, but are no longer offered.

To save tokens, responses are short:

- empty fields are not sent;
- `recall` returns the top 10 notes, `list` the 30 most recent (`limit` goes up to 200, then
  `cursor` gives the rest, and `total` the number of notes found by `recall`);
- a long note arrives as an excerpt, with `truncated: true`: `read` gives it whole, `full: true`
  gives them all whole;
- a write returns the beginning of the text, a created row only its identifier;
- `base_list` lists tables without their columns; `base` (identifier, prefix or name) gives one table with its `name:type` columns (`*`: required); `full: true` details them.
