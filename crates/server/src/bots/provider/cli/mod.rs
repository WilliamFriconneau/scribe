// SPDX-License-Identifier: AGPL-3.0-only
//! Providers that drive an agent command line program: the pi coding agent
//! (#211), Claude Code (#210), OpenCode (#212) and Codex (#393).
//!
//! - [`runner`]: the provider and session types, shared by both agents;
//! - [`dialect`]: what differs between agents (command line, input and output
//!   lines), with [`pi`] and [`claude`] as the two dialects;
//! - [`mcp`]: the neutral MCP configuration of a session and its rendering in
//!   each agent's own format; the memory entry of #263 plugs in there;
//! - [`stage`]: the per-session directories and the credential handling;
//! - [`version`]: the version probe and policy (#256).
//!
//! The design and the sources of every flag are in `docs/bots-providers.md`.

pub mod claude;
pub mod codex;
pub mod dialect;
pub mod mcp;
pub mod opencode;
pub mod pi;
pub mod runner;
pub mod stage;
pub mod version;

pub use claude::ClaudeDialect;
pub use codex::CodexDialect;
pub use dialect::Dialect;
pub use opencode::OpenCodeDialect;
pub use pi::PiDialect;
pub use runner::{
    recommended_policy, CliLimits, CliProvider, CliSession, CliSettings, MemoryBinding, TestFailure,
    TestReport, VersionReport,
};

#[cfg(test)]
mod fixture_tests;
