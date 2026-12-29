// SPDX-License-Identifier: AGPL-3.0-only
//! Registry of MCP servers for the bots (#265) and the registry half of the MCP gateway (#270).
//!
//! What is here: the registry and its routes ([`routes`]), the sealed secrets ([`secrets`]) and
//! their redaction ([`redact`]), a minimal MCP client ([`client`]), the connection manager with
//! timeouts, restart policy and size caps ([`manager`]), the grants of servers to branches with
//! tighten-only inheritance ([`grants`]) and the use of a granted tool by the demo provider
//! ([`run`]).
//!
//! Follow-ups, deliberately not part of this increment:
//! - injection of the granted servers into the MCP configuration of real provider CLIs (each CLI
//!   has its own format; see #265);
//! - re-exposure of the registered tools through Scribe's own MCP endpoint with grants per client
//!   and chained reads (#270). The grants table already carries a `client` column for it;
//! - import from an existing client configuration file, and approval modes for untrusted servers
//!   beyond "a tool that writes asks first".

pub mod client;
pub mod grants;
pub mod manager;
pub mod redact;
pub mod routes;
pub mod run;
pub mod secrets;
