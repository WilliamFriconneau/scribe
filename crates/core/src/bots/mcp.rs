// SPDX-License-Identifier: AGPL-3.0-only
//! Registry of MCP servers (#265, registry half of #270): storage side.
//!
//! The registry lives in the account database next to the bot tables and follows its backup and
//! encryption. Schema version 4 adds only tables, so an older build opens the database unchanged.
//!
//! - `mcp_servers`: one row per registered server (STDIO command or remote URL). Environment
//!   variables and headers that are not secret are kept in the row; secret ones are never in it.
//! - `mcp_secrets`: sealed secret values, write-only by construction: no query here returns a
//!   sealed value except [`Store::mcp_secrets_sealed`], which only the connection manager calls.
//!   The sealing key is held by the server crate; this module only stores opaque text.
//! - `mcp_tools`: the tools a server announced, with the classification (read only or not) and
//!   the per-tool enable switch.
//! - `mcp_grants`: which spaces (and so which bots) may use a server. A grant carries a `client`
//!   so that grants per client (the gateway, #270) need no migration; the bots use `bots`.
//! - `mcp_calls`: journal of every call, with bounded payloads.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::store::Store;

pub(crate) const UP: &str = r#"
CREATE TABLE IF NOT EXISTS mcp_servers (
    id TEXT PRIMARY KEY,
    account TEXT NOT NULL,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    kind TEXT NOT NULL CHECK (kind IN ('stdio', 'http')),
    command TEXT NOT NULL DEFAULT '',
    args TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(args)),
    cwd TEXT NOT NULL DEFAULT '',
    url TEXT NOT NULL DEFAULT '',
    env_plain TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(env_plain)),
    headers_plain TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(headers_plain)),
    net_ports TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(net_ports)),
    read_paths TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(read_paths)),
    connect_timeout_ms INTEGER NOT NULL DEFAULT 10000 CHECK (connect_timeout_ms > 0),
    call_timeout_ms INTEGER NOT NULL DEFAULT 30000 CHECK (call_timeout_ms > 0),
    max_output_bytes INTEGER NOT NULL DEFAULT 65536 CHECK (max_output_bytes > 0),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    status TEXT NOT NULL DEFAULT 'unknown' CHECK (status IN ('unknown', 'connected', 'error')),
    status_detail TEXT NOT NULL DEFAULT '',
    tool_count INTEGER NOT NULL DEFAULT 0,
    last_test_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (account, name)
);
CREATE TABLE IF NOT EXISTS mcp_secrets (
    server_id TEXT NOT NULL REFERENCES mcp_servers (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('env', 'header')),
    name TEXT NOT NULL CHECK (length(name) > 0),
    sealed TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (server_id, kind, name)
);
CREATE TABLE IF NOT EXISTS mcp_tools (
    server_id TEXT NOT NULL REFERENCES mcp_servers (id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(name) > 0),
    description TEXT NOT NULL DEFAULT '',
    input_schema TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(input_schema)),
    read_only INTEGER NOT NULL DEFAULT 0 CHECK (read_only IN (0, 1)),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    PRIMARY KEY (server_id, name)
);
CREATE TABLE IF NOT EXISTS mcp_grants (
    account TEXT NOT NULL,
    server_id TEXT NOT NULL REFERENCES mcp_servers (id) ON DELETE CASCADE,
    client TEXT NOT NULL DEFAULT 'bots' CHECK (length(client) > 0),
    space TEXT NOT NULL CHECK (length(trim(space)) > 0),
    tools TEXT CHECK (tools IS NULL OR json_valid(tools)),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (server_id, client, space)
);
CREATE TABLE IF NOT EXISTS mcp_calls (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    server_id TEXT NOT NULL,
    server_name TEXT NOT NULL,
    client TEXT NOT NULL DEFAULT 'bots',
    space TEXT NOT NULL DEFAULT '',
    run_id INTEGER,
    tool TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'running', 'ok', 'error', 'refused', 'declined')),
    widget TEXT NOT NULL DEFAULT '',
    args TEXT NOT NULL DEFAULT '{}',
    result TEXT NOT NULL DEFAULT '',
    duration_ms INTEGER,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS mcp_calls_by_server ON mcp_calls (account, server_id, id);
"#;

pub(crate) const DOWN: &str = r#"
DROP TABLE IF EXISTS mcp_calls;
DROP TABLE IF EXISTS mcp_grants;
DROP TABLE IF EXISTS mcp_tools;
DROP TABLE IF EXISTS mcp_secrets;
DROP TABLE IF EXISTS mcp_servers;
"#;

/// Largest args or result text kept in the journal, in bytes.
pub const MAX_JOURNAL_BYTES: usize = 2048;
/// Largest tool description kept, in bytes.
pub const MAX_DESCRIPTION_BYTES: usize = 1024;
/// Largest input schema kept per tool, in bytes.
pub const MAX_SCHEMA_BYTES: usize = 16 * 1024;
/// Client name of the bots module.
pub const CLIENT_BOTS: &str = "bots";

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// One registered server, without any secret value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerRow {
    pub id: String,
    pub account: String,
    pub name: String,
    /// `stdio` or `http`.
    pub kind: String,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub url: String,
    /// Environment variables that are not secret.
    pub env_plain: BTreeMap<String, String>,
    /// Headers that are not secret.
    pub headers_plain: BTreeMap<String, String>,
    /// TCP ports a STDIO server may connect to (none: no network).
    pub net_ports: Vec<u16>,
    /// Extra read-only locations of a STDIO server.
    pub read_paths: Vec<String>,
    pub connect_timeout_ms: u64,
    pub call_timeout_ms: u64,
    pub max_output_bytes: u64,
    pub enabled: bool,
    /// `unknown`, `connected` or `error`.
    pub status: String,
    pub status_detail: String,
    pub tool_count: u64,
    pub last_test_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A tool announced by a server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolRow {
    pub name: String,
    pub description: String,
    pub input_schema: String,
    /// Classified read only (annotation `readOnlyHint` true and not destructive).
    pub read_only: bool,
    pub enabled: bool,
}

/// A grant of a server to a space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantRow {
    pub server_id: String,
    pub client: String,
    pub space: String,
    /// `None`: every enabled tool of the server. `Some`: only these.
    pub tools: Option<Vec<String>>,
}

/// One journaled call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRow {
    pub id: i64,
    pub server_id: String,
    pub server_name: String,
    pub client: String,
    pub space: String,
    pub tool: String,
    pub status: String,
    pub args: String,
    pub result: String,
    pub duration_ms: Option<i64>,
    pub created_at: i64,
}

fn json_of<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

fn server_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<ServerRow> {
    let list = |text: String| serde_json::from_str::<Vec<String>>(&text).unwrap_or_default();
    let map = |text: String| serde_json::from_str::<BTreeMap<String, String>>(&text).unwrap_or_default();
    Ok(ServerRow {
        id: row.get("id")?,
        account: row.get("account")?,
        name: row.get("name")?,
        kind: row.get("kind")?,
        command: row.get("command")?,
        args: list(row.get("args")?),
        cwd: row.get("cwd")?,
        url: row.get("url")?,
        env_plain: map(row.get("env_plain")?),
        headers_plain: map(row.get("headers_plain")?),
        net_ports: serde_json::from_str(&row.get::<_, String>("net_ports")?).unwrap_or_default(),
        read_paths: list(row.get("read_paths")?),
        connect_timeout_ms: row.get::<_, i64>("connect_timeout_ms")?.max(1) as u64,
        call_timeout_ms: row.get::<_, i64>("call_timeout_ms")?.max(1) as u64,
        max_output_bytes: row.get::<_, i64>("max_output_bytes")?.max(1) as u64,
        enabled: row.get::<_, i64>("enabled")? == 1,
        status: row.get("status")?,
        status_detail: row.get("status_detail")?,
        tool_count: row.get::<_, i64>("tool_count")?.max(0) as u64,
        last_test_at: row.get("last_test_at")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

impl Store {
    /// Whether another server of the account already has this name.
    pub fn mcp_name_taken(&self, account: &str, name: &str, except: Option<&str>) -> Result<bool> {
        let found: i64 = self.conn.query_row(
            "SELECT count(*) FROM mcp_servers WHERE account = ?1 AND lower(name) = lower(?2) AND id <> ?3",
            params![account, name, except.unwrap_or("")],
            |row| row.get(0),
        )?;
        Ok(found > 0)
    }

    /// Add a server. The name must be free (case-insensitively) within the account.
    pub fn mcp_server_insert(&self, server: &ServerRow) -> Result<()> {
        if self.mcp_name_taken(&server.account, &server.name, None)? {
            return Err(Error::Invalid("a server with this name already exists".into()));
        }
        self.conn.execute(
            "INSERT INTO mcp_servers (id, account, name, kind, command, args, cwd, url, env_plain, headers_plain,
                net_ports, read_paths, connect_timeout_ms, call_timeout_ms, max_output_bytes, enabled,
                created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17)",
            params![
                server.id,
                server.account,
                server.name,
                server.kind,
                server.command,
                json_of(&server.args),
                server.cwd,
                server.url,
                json_of(&server.env_plain),
                json_of(&server.headers_plain),
                json_of(&server.net_ports),
                json_of(&server.read_paths),
                server.connect_timeout_ms as i64,
                server.call_timeout_ms as i64,
                server.max_output_bytes as i64,
                server.enabled as i64,
                server.created_at,
            ],
        )?;
        Ok(())
    }

    /// Replace the settings of a server (status fields are not touched).
    pub fn mcp_server_update(&self, server: &ServerRow, now: i64) -> Result<bool> {
        if self.mcp_name_taken(&server.account, &server.name, Some(&server.id))? {
            return Err(Error::Invalid("a server with this name already exists".into()));
        }
        let changed = self.conn.execute(
            "UPDATE mcp_servers SET name = ?3, kind = ?4, command = ?5, args = ?6, cwd = ?7, url = ?8,
                env_plain = ?9, headers_plain = ?10, net_ports = ?11, read_paths = ?12,
                connect_timeout_ms = ?13, call_timeout_ms = ?14, max_output_bytes = ?15, enabled = ?16,
                updated_at = ?17
             WHERE account = ?1 AND id = ?2",
            params![
                server.account,
                server.id,
                server.name,
                server.kind,
                server.command,
                json_of(&server.args),
                server.cwd,
                server.url,
                json_of(&server.env_plain),
                json_of(&server.headers_plain),
                json_of(&server.net_ports),
                json_of(&server.read_paths),
                server.connect_timeout_ms as i64,
                server.call_timeout_ms as i64,
                server.max_output_bytes as i64,
                server.enabled as i64,
                now,
            ],
        )?;
        Ok(changed == 1)
    }

    pub fn mcp_server_get(&self, account: &str, id: &str) -> Result<Option<ServerRow>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM mcp_servers WHERE account = ?1 AND id = ?2", params![account, id], server_from)
            .optional()?)
    }

    /// Servers of the account, by name.
    pub fn mcp_servers_of(&self, account: &str) -> Result<Vec<ServerRow>> {
        let mut statement =
            self.conn.prepare("SELECT * FROM mcp_servers WHERE account = ?1 ORDER BY lower(name), id")?;
        let rows = statement.query_map(params![account], server_from)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Delete a server with its secrets, tools and grants. The journal of calls stays.
    pub fn mcp_server_delete(&self, account: &str, id: &str) -> Result<bool> {
        let changed =
            self.conn.execute("DELETE FROM mcp_servers WHERE account = ?1 AND id = ?2", params![account, id])?;
        Ok(changed == 1)
    }

    /// Record the outcome of a connection test.
    pub fn mcp_server_status(
        &self,
        account: &str,
        id: &str,
        status: &str,
        detail: &str,
        tool_count: u64,
        now: i64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE mcp_servers SET status = ?3, status_detail = ?4, tool_count = ?5, last_test_at = ?6
             WHERE account = ?1 AND id = ?2",
            params![account, id, status, clip(detail, 300), tool_count as i64, now],
        )?;
        Ok(())
    }

    // ---- secrets ------------------------------------------------------------------------

    /// Store (or overwrite: this is the rotation) one sealed secret of a server.
    pub fn mcp_secret_put(&self, account: &str, server: &str, kind: &str, name: &str, sealed: &str, now: i64) -> Result<()> {
        if self.mcp_server_get(account, server)?.is_none() {
            return Err(Error::NotFound("server".into()));
        }
        self.conn.execute(
            "INSERT INTO mcp_secrets (server_id, kind, name, sealed, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (server_id, kind, name) DO UPDATE SET sealed = excluded.sealed, updated_at = excluded.updated_at",
            params![server, kind, name, sealed, now],
        )?;
        Ok(())
    }

    /// The names of the secrets of a server, never their values: `(kind, name)`.
    pub fn mcp_secret_names(&self, account: &str, server: &str) -> Result<Vec<(String, String)>> {
        let mut statement = self.conn.prepare(
            "SELECT s.kind, s.name FROM mcp_secrets s JOIN mcp_servers m ON m.id = s.server_id
             WHERE m.account = ?1 AND s.server_id = ?2 ORDER BY s.kind, s.name",
        )?;
        let rows = statement.query_map(params![account, server], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// The sealed values, for the connection manager only: `(kind, name, sealed)`.
    pub fn mcp_secrets_sealed(&self, account: &str, server: &str) -> Result<Vec<(String, String, String)>> {
        let mut statement = self.conn.prepare(
            "SELECT s.kind, s.name, s.sealed FROM mcp_secrets s JOIN mcp_servers m ON m.id = s.server_id
             WHERE m.account = ?1 AND s.server_id = ?2 ORDER BY s.kind, s.name",
        )?;
        let rows = statement.query_map(params![account, server], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Remove the secrets of a server that are not in `keep` (`(kind, name)`).
    pub fn mcp_secrets_retain(&self, account: &str, server: &str, keep: &[(String, String)]) -> Result<()> {
        for (kind, name) in self.mcp_secret_names(account, server)? {
            if !keep.iter().any(|(k, n)| *k == kind && *n == name) {
                self.conn.execute(
                    "DELETE FROM mcp_secrets WHERE server_id = ?1 AND kind = ?2 AND name = ?3",
                    params![server, kind, name],
                )?;
            }
        }
        Ok(())
    }

    // ---- tools --------------------------------------------------------------------------

    /// Tools of a server, by name.
    pub fn mcp_tools_of(&self, account: &str, server: &str) -> Result<Vec<ToolRow>> {
        let mut statement = self.conn.prepare(
            "SELECT t.name, t.description, t.input_schema, t.read_only, t.enabled
             FROM mcp_tools t JOIN mcp_servers m ON m.id = t.server_id
             WHERE m.account = ?1 AND t.server_id = ?2 ORDER BY t.name",
        )?;
        let rows = statement.query_map(params![account, server], |row| {
            Ok(ToolRow {
                name: row.get(0)?,
                description: row.get(1)?,
                input_schema: row.get(2)?,
                read_only: row.get::<_, i64>(3)? == 1,
                enabled: row.get::<_, i64>(4)? == 1,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Replace the tool list after a successful listing. A tool that was already known keeps its
    /// switch, unless it changed from read only to a tool that writes: then it is switched off
    /// until the administrator enables it again. A new tool is on only when it is read only.
    pub fn mcp_tools_replace(&self, account: &str, server: &str, tools: &[ToolRow]) -> Result<()> {
        if self.mcp_server_get(account, server)?.is_none() {
            return Err(Error::NotFound("server".into()));
        }
        let before = self.mcp_tools_of(account, server)?;
        self.conn.execute("DELETE FROM mcp_tools WHERE server_id = ?1", params![server])?;
        for tool in tools {
            let enabled = match before.iter().find(|old| old.name == tool.name) {
                Some(old) if old.read_only && !tool.read_only => false,
                Some(old) => old.enabled,
                None => tool.read_only,
            };
            self.conn.execute(
                "INSERT OR REPLACE INTO mcp_tools (server_id, name, description, input_schema, read_only, enabled)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    server,
                    tool.name,
                    clip(&tool.description, MAX_DESCRIPTION_BYTES),
                    if tool.input_schema.len() > MAX_SCHEMA_BYTES { "{}".to_string() } else { tool.input_schema.clone() },
                    tool.read_only as i64,
                    enabled as i64,
                ],
            )?;
        }
        Ok(())
    }

    pub fn mcp_tool_enable(&self, account: &str, server: &str, tool: &str, enabled: bool) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE mcp_tools SET enabled = ?4 WHERE server_id = ?2 AND name = ?3
               AND EXISTS (SELECT 1 FROM mcp_servers WHERE id = ?2 AND account = ?1)",
            params![account, server, tool, enabled as i64],
        )?;
        Ok(changed == 1)
    }

    // ---- grants -------------------------------------------------------------------------

    /// Grants of one client (every server of the account when `server` is `None`).
    pub fn mcp_grants_of(&self, account: &str, server: Option<&str>, client: &str) -> Result<Vec<GrantRow>> {
        let mut statement = self.conn.prepare(
            "SELECT g.server_id, g.client, g.space, g.tools FROM mcp_grants g
             WHERE g.account = ?1 AND g.client = ?2 AND (?3 IS NULL OR g.server_id = ?3) ORDER BY g.server_id, g.space",
        )?;
        let rows = statement.query_map(params![account, client, server], |row| {
            let tools: Option<String> = row.get(3)?;
            Ok(GrantRow {
                server_id: row.get(0)?,
                client: row.get(1)?,
                space: row.get(2)?,
                tools: tools.and_then(|text| serde_json::from_str(&text).ok()),
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn mcp_grant_set(&self, account: &str, grant: &GrantRow, now: i64) -> Result<()> {
        if self.mcp_server_get(account, &grant.server_id)?.is_none() {
            return Err(Error::NotFound("server".into()));
        }
        let tools = grant.tools.as_ref().map(json_of);
        self.conn.execute(
            "INSERT INTO mcp_grants (account, server_id, client, space, tools, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (server_id, client, space) DO UPDATE SET tools = excluded.tools, updated_at = excluded.updated_at",
            params![account, grant.server_id, grant.client, grant.space, tools, now],
        )?;
        Ok(())
    }

    pub fn mcp_grant_clear(&self, account: &str, server: &str, client: &str, space: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "DELETE FROM mcp_grants WHERE account = ?1 AND server_id = ?2 AND client = ?3 AND space = ?4",
            params![account, server, client, space],
        )?;
        Ok(changed == 1)
    }

    // ---- journal of calls ---------------------------------------------------------------

    /// Open a journal row. Args are bounded here; the caller has redacted them already.
    #[allow(clippy::too_many_arguments)]
    pub fn mcp_call_begin(
        &self,
        account: &str,
        server: &ServerRow,
        client: &str,
        space: &str,
        run: Option<i64>,
        tool: &str,
        status: &str,
        widget: &str,
        args: &str,
        now: i64,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO mcp_calls (account, server_id, server_name, client, space, run_id, tool, status, widget, args, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                account,
                server.id,
                clip(&server.name, 120),
                client,
                clip(space, 200),
                run,
                clip(tool, 200),
                status,
                clip(widget, 200),
                clip(args, MAX_JOURNAL_BYTES),
                now
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn mcp_call_finish(&self, account: &str, id: i64, status: &str, result: &str, duration_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE mcp_calls SET status = ?3, result = ?4, duration_ms = ?5 WHERE account = ?1 AND id = ?2",
            params![account, id, status, clip(result, MAX_JOURNAL_BYTES), duration_ms],
        )?;
        Ok(())
    }

    /// Take a pending call of a widget exactly once: the first caller gets it, a replay gets nothing.
    pub fn mcp_call_claim(&self, account: &str, space: &str, widget: &str) -> Result<Option<(i64, String, String, String)>> {
        let found: Option<(i64, String, String, String)> = self
            .conn
            .query_row(
                "SELECT id, server_id, tool, args FROM mcp_calls
                 WHERE account = ?1 AND space = ?2 AND widget = ?3 AND status = 'pending' ORDER BY id DESC LIMIT 1",
                params![account, space, widget],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((id, server, tool, args)) = found else { return Ok(None) };
        let taken = self.conn.execute("UPDATE mcp_calls SET status = 'running' WHERE id = ?1 AND status = 'pending'", params![id])?;
        Ok((taken == 1).then_some((id, server, tool, args)))
    }

    /// Recent calls of a server, newest first.
    pub fn mcp_calls_of(&self, account: &str, server: &str, limit: usize) -> Result<Vec<CallRow>> {
        let mut statement = self.conn.prepare(
            "SELECT id, server_id, server_name, client, space, tool, status, args, result, duration_ms, created_at
             FROM mcp_calls WHERE account = ?1 AND server_id = ?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(params![account, server, limit as i64], |row| {
            Ok(CallRow {
                id: row.get(0)?,
                server_id: row.get(1)?,
                server_name: row.get(2)?,
                client: row.get(3)?,
                space: row.get(4)?,
                tool: row.get(5)?,
                status: row.get(6)?,
                args: row.get(7)?,
                result: row.get(8)?,
                duration_ms: row.get(9)?,
                created_at: row.get(10)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }
}

/// Tools a space may use from a server, with tighten-only inheritance.
///
/// `chain` holds the grants that apply to the space or to one of its ancestors, ordered from the
/// root down to the space itself. `enabled` is the set of tools the administrator switched on for
/// the server. The result is `None` when no space of the chain grants the server, else the tools.
///
/// The topmost grant is the grant itself; each grant below it can only narrow: a tool listed by a
/// descendant that its ancestors do not allow is ignored, so a descendant never widens.
pub fn effective_tools(chain: &[&GrantRow], enabled: &[String]) -> Option<Vec<String>> {
    if chain.is_empty() {
        return None;
    }
    let mut allowed: Vec<String> = enabled.to_vec();
    for grant in chain {
        if let Some(only) = &grant.tools {
            allowed.retain(|tool| only.contains(tool));
        }
    }
    allowed.sort();
    allowed.dedup();
    Some(allowed)
}
