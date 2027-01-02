// SPDX-License-Identifier: AGPL-3.0-only
//! Per-space bots: storage side of the bots module.
//!
//! Compiled only with the `bots` cargo feature. Without it, nothing here exists
//! and the database, the journal and the public API are unchanged.
//!
//! The boundary is decided in `docs/adr/0001-bots-module.md`. For now the module
//! holds the tables ([`schema`]), kept in the account database next to the cards;
//! the server side (configuration, routes) lives in `arcula-server`'s `bots` module.

pub mod bootstrap;
pub mod exchanges;
pub(crate) mod lifecycle;
pub mod providers;
pub mod schema;
pub mod read;
pub mod pending;
pub mod write;
pub mod mcp;
pub mod autonomy;
pub mod todo_source;
