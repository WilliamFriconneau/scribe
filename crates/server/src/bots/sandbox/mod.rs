// SPDX-License-Identifier: AGPL-3.0-only
//! Confinement of provider processes (#254).
//!
//! Every provider that runs a process of its own runs it inside a sandbox: a
//! file system allow-list limited to one workspace, no access to the data of
//! the server or to the workspaces of other nodes, a scrubbed environment,
//! no network unless a policy allows TCP ports, and resource limits. The demo
//! provider runs no process and needs none.
//!
//! - [`policy`]: the policy as data, and [`policy::merge`], which only tightens.
//! - [`launcher`]: wraps a command so that it starts through the helper.
//! - [`helper`]: the process that confines itself and then runs the provider.
//! - [`gate`]: refuses providers when the sandbox is unavailable, unless an
//!   administrator override is journaled.
//!
//! The threat model and the limits are in `docs/bots-sandbox.md`.

pub mod gate;
pub mod helper;
pub mod launcher;
pub mod policy;

pub use gate::{
    probe, AdminOverride, Availability, Confinement, FileJournal, MemoryJournal, OverrideEntry,
    OverrideJournal, ProviderKind, ENV_ALLOW_UNCONFINED,
};
pub use helper::{helper_main, HELPER_ARG};
pub use launcher::{LaunchSpec, Launcher, SandboxError};
pub use policy::{merge, NetworkPolicy, ResourceLimits, SandboxPolicy};
