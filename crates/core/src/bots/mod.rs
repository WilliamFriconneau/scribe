// SPDX-License-Identifier: AGPL-3.0-only
//! Per-space bots: storage side of the bots module.
//!
//! Compiled only with the `bots` cargo feature. Without it, nothing here exists
//! and the database, the journal and the public API are unchanged.
//!
//! The module is empty on purpose: it fixes the boundary decided in
//! `docs/adr/0001-bots-module.md`. The bot tables, kept in the account database
//! next to the cards, are added by the schema ticket (#203); the server side
//! (configuration, routes) lives in `arcula-server`'s `bots` module.
