// SPDX-License-Identifier: AGPL-3.0-only
//! The harness manager: set up harnesses (the programs that run an agent) and
//! accounts (access to models) from the Scribe interface (#264, #210, #211, #212).
//!
//! - [`catalogue`]: the known harnesses, with pinned versions and integrity data;
//! - [`install`], [`layout`]: planning, downloading, verifying, activating and rolling back;
//! - [`detect`]: programs that are already installed, and the version probe;
//! - [`accounts`], [`login`]: write-only accounts and the guided subscription sign-in;
//! - [`models`]: model discovery, efforts and presets;
//! - [`routes`]: the API under `/api/bots/v1/harness/`, mounted behind the guard of the
//!   bots router, and the page at `/harnesses`;
//! - [`strings`]: the texts of the screens, French and English.
//!
//! The design and its sources are in `docs/bots-harnesses.md`.

pub mod accounts;
#[path = "known.rs"]
pub mod catalogue;
pub mod detect;
pub mod files;
pub mod install;
pub mod layout;
pub mod legacy;
pub mod legacy_routes;
pub mod login;
pub mod models;
pub mod routes;
pub mod strings;

use std::sync::Arc;

use super::provider_config::ProvidersConfig;

/// Shared state of the harness routes.
pub struct HarnessRuntime {
    pub config: ProvidersConfig,
    pub installer: Arc<install::Installer>,
    pub logins: login::Logins,
}

impl HarnessRuntime {
    pub fn new(config: ProvidersConfig) -> Self {
        HarnessRuntime { config, installer: Arc::new(install::Installer::default()), logins: login::Logins::default() }
    }

    pub fn home(&self) -> Option<layout::Home> {
        self.config.harness_home.clone().map(layout::Home::new)
    }

    pub fn accounts(&self) -> Option<accounts::Store> {
        self.config.home.clone().map(accounts::Store::new)
    }

    /// The shipped catalogue, or the one a test brought.
    pub fn catalogue(&self) -> &catalogue::Catalogue {
        self.config.catalogue.as_deref().unwrap_or_else(|| catalogue::catalogue())
    }

    pub fn source(&self) -> install::Source {
        install::Source { base: self.config.registry_base.clone() }
    }
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
