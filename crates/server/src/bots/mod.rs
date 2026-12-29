// SPDX-License-Identifier: AGPL-3.0-only
//! Per-space bots: server side of the bots module.
//!
//! Compiled only with the `bots` cargo feature. Even when compiled in, the module
//! does nothing until it is switched on in [`BotsConfig`], so enabling the feature
//! at build time changes no behavior by itself.
//!
//! The module is empty on purpose: it fixes the boundary decided in
//! `docs/adr/0001-bots-module.md`. Storage lives in `arcula-core`'s `bots` module;
//! routes, the provider interface and the other parts are added by later tickets
//! listed in #236.

mod config;
pub mod provider;
pub mod sandbox;

pub use config::BotsConfig;
