// SPDX-License-Identifier: AGPL-3.0-only
//! Per-space bots: server side of the bots module.
//!
//! Compiled only with the `bots` cargo feature. Even when compiled in, the module
//! does nothing until it is switched on in [`BotsConfig`], so enabling the feature
//! at build time changes no behavior by itself.
//!
//! The module fixes the boundary decided in `docs/adr/0001-bots-module.md`. Storage
//! lives in `arcula-core`'s `bots` module. This crate holds the configuration, the
//! authentication of the workspace ([`auth`]: account session or local single-user
//! token), the routes of the workspace and the read-only half of the versioned API
//! (`web`, `api`; contract in `docs/bots-api-draft.md`), the chat WebSocket (`chat`),
//! the turn engine with delegation (`engine`), the perimeter (`perimeter`), the
//! widget schemas (`widget`), the demo script (`demo_script`) and the tickets (`tickets`: the
//! service, the ticket tools and the widget actions; `ticket_routes`: the HTTP routes). The provider
//! interface is in `provider`. The other parts are added by later tickets listed
//! in #236.

pub mod admin;
mod api;
mod attachments;
pub mod autonomy;
mod approval_routes;
mod auth;
mod binding;
mod binding_routes;
mod chat;
mod config;
mod connections_routes;
mod demo_script;
mod engine;
pub mod harness;
mod files_routes;
mod laws_routes;
pub mod memory_guard;
mod memory_routes;
pub mod memory_session;
pub mod mcp;
mod perimeter;
pub mod prompt_build;
pub mod role_policy;
pub mod provider;
pub mod provider_config;
mod provider_routes;
mod roles_routes;
pub mod sandbox;
mod space_routes;
pub mod stdio_memory;
mod ticket_routes;
mod todo_source_routes;
mod tickets;
pub mod tree_events;
mod web;
mod widget;

pub use auth::{authorize, Authenticator, Identity, Intent, LocalTokenAuth, Refusal, Runtime, SessionAuth};
pub use chat::ChatHub;
pub use engine::Engine;
pub use config::BotsConfig;
pub use web::{asset_paths, router, BotsState, Shell, API_BASE, SHELL_CSP};

/// The permanent roles of a folder, resolved from the live memory (docs/bots-roles.md). `None`
/// when the settings cannot be read.
pub fn roles_of(store: &arcula_core::Store, state: &arcula_core::State, account: &str, space: &str) -> Option<arcula_core::roles::Roles> {
    let settings = store.bot_settings_of(account).ok()?;
    let instructions = store
        .bots_of(account)
        .ok()?
        .into_iter()
        .filter(|(_, bot)| bot.retired_at.is_none())
        .map(|(name, bot)| (name, bot.instructions))
        .collect();
    let tree = arcula_core::laws::Tree::new(api::visible(state, account), Some(config::BotsConfig::from_env().general_space.as_str()).filter(|g| !g.is_empty()));
    Some(arcula_core::roles::resolve(state, account, &tree, &settings, &instructions, space))
}
