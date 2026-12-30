// SPDX-License-Identifier: AGPL-3.0-only
//! Neutral MCP configuration of one agent session, and its rendering in the
//! format of each command line agent.
//!
//! The session asks its [`McpSource`] for the servers to connect. Today the
//! source is a fixed list; the memory entry of #263 and the MCP registry of
//! #265 plug in here by implementing the trait, without touching a dialect.
//!
//! INTEGRATION(#263): the scoped STDIO memory entry is produced by the server
//! outside the agent sandbox and handed over as a stdio command entry. When
//! that interface lands (branch `feat/263-stdio-memory`), implement
//! [`McpSource`] on top of it and register it with
//! `CliProviderBuilder::mcp_source`. Until then the default source is empty:
//! an agent started by this layer has no memory tool, which is the safe
//! default.

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// One stdio MCP server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerSpec {
    /// Server name, `[A-Za-z0-9_-]`, 1 to 40 characters. Tools appear to the
    /// model as `mcp__<name>__<tool>` in both agents.
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Why a configuration was refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum McpConfigError {
    #[error("invalid MCP server name {0:?}")]
    Name(String),
    #[error("MCP server {0} appears twice")]
    Duplicate(String),
    #[error("MCP server {0} has an empty command")]
    Command(String),
}

/// The servers of one session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpConfig {
    pub servers: Vec<McpServerSpec>,
}

impl McpConfig {
    pub fn is_empty(&self) -> bool {
        self.servers.is_empty()
    }

    pub fn validate(&self) -> Result<(), McpConfigError> {
        let mut seen = std::collections::BTreeSet::new();
        for server in &self.servers {
            let ok = !server.name.is_empty()
                && server.name.len() <= 40
                && server
                    .name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            if !ok {
                return Err(McpConfigError::Name(server.name.clone()));
            }
            if server.command.trim().is_empty() {
                return Err(McpConfigError::Command(server.name.clone()));
            }
            // Servers that differ only by `-` versus `_` collide in pi.
            if !seen.insert(server.name.replace('-', "_")) {
                return Err(McpConfigError::Duplicate(server.name.clone()));
            }
        }
        Ok(())
    }

    fn entries(&self, with_type: bool) -> Value {
        let mut servers = Map::new();
        for server in &self.servers {
            let mut entry = Map::new();
            if with_type {
                entry.insert("type".into(), json!("stdio"));
            }
            entry.insert("command".into(), json!(server.command));
            entry.insert("args".into(), json!(server.args));
            if !server.env.is_empty() {
                entry.insert("env".into(), json!(server.env));
            }
            servers.insert(server.name.clone(), Value::Object(entry));
        }
        json!({ "mcpServers": servers })
    }

    /// The document for `claude --mcp-config` (used with `--strict-mcp-config`).
    /// Source: Claude Code MCP documentation, `mcpServers` with `type`, `command`,
    /// `args`, `env`.
    pub fn render_claude(&self) -> Value {
        self.entries(true)
    }

    /// The document for `<agent-dir>/mcp.json` of pi. Source: pi `docs/mcp.md`
    /// ("The format matches other MCP clients"; stdio servers use `command`,
    /// `args`, `env`).
    ///
    /// Every server is declared `direct` (pi `docs/mcp.md`, "Control tool exposure"): the
    /// default `codemode` exposure does not declare the tools to the model, which then cannot
    /// find the memory tools and goes looking for them with the shell.
    pub fn render_pi(&self) -> Value {
        let mut doc = self.entries(false);
        if let Some(servers) = doc.get_mut("mcpServers").and_then(Value::as_object_mut) {
            for entry in servers.values_mut() {
                if let Some(entry) = entry.as_object_mut() {
                    entry.insert("exposure".into(), json!("direct"));
                }
            }
        }
        doc
    }
}

/// Where the MCP servers of a session come from.
pub trait McpSource: Send + Sync {
    /// The servers for a new session. `session` is an opaque identifier of the
    /// session, for sources that bind a process to it.
    fn servers_for(&self, session: &str) -> Result<McpConfig, String>;
}

/// A fixed list of servers (and the empty default).
#[derive(Clone, Debug, Default)]
pub struct StaticMcp(pub McpConfig);

impl McpSource for StaticMcp {
    fn servers_for(&self, _session: &str) -> Result<McpConfig, String> {
        Ok(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(name: &str) -> McpServerSpec {
        McpServerSpec {
            name: name.into(),
            command: "/usr/bin/true".into(),
            args: vec!["--scope".into(), "x".into()],
            env: BTreeMap::from([("MODE".to_string(), "ro".to_string())]),
        }
    }

    #[test]
    fn both_formats_carry_the_same_command_entry() {
        let config = McpConfig {
            servers: vec![server("memory")],
        };
        config.validate().unwrap();
        let claude = config.render_claude();
        assert_eq!(claude["mcpServers"]["memory"]["type"], "stdio");
        assert_eq!(claude["mcpServers"]["memory"]["command"], "/usr/bin/true");
        let pi = config.render_pi();
        assert!(pi["mcpServers"]["memory"].get("type").is_none());
        assert_eq!(pi["mcpServers"]["memory"]["args"][1], "x");
        assert_eq!(pi["mcpServers"]["memory"]["env"]["MODE"], "ro");
    }

    #[test]
    fn names_and_commands_are_checked() {
        let bad = |s: McpServerSpec| McpConfig { servers: vec![s] }.validate();
        assert!(matches!(bad(server("a b")), Err(McpConfigError::Name(_))));
        assert!(matches!(bad(server("")), Err(McpConfigError::Name(_))));
        let mut s = server("ok");
        s.command = " ".into();
        assert!(matches!(bad(s), Err(McpConfigError::Command(_))));
        let dup = McpConfig {
            servers: vec![server("a-b"), server("a_b")],
        };
        assert!(matches!(dup.validate(), Err(McpConfigError::Duplicate(_))));
        assert!(McpConfig::default().validate().is_ok());
        assert_eq!(McpConfig::default().render_pi()["mcpServers"], json!({}));
    }
}
