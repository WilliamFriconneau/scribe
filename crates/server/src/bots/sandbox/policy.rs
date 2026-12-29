// SPDX-License-Identifier: AGPL-3.0-only
//! The sandbox policy: what a provider process may touch.
//!
//! A policy is plain data. It is validated before use, it can be written as
//! JSON (the launcher hands it to the confined helper), and it is inherited
//! down the tree of bots through [`merge`], which can only tighten it.

use super::super::memory_guard::{GuardError, WriteGuard};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// Most TCP ports a policy may allow.
pub const MAX_PORTS: usize = 16;

/// System locations a provider process may read and execute by default.
/// Paths that do not exist on the machine are ignored.
pub const DEFAULT_READ_ONLY: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/etc/ld.so.cache",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    "/etc/ssl/certs",
    "/etc/ca-certificates",
    "/etc/resolv.conf",
    "/etc/hosts",
    "/etc/nsswitch.conf",
    "/etc/localtime",
];

/// Environment variables inherited from the server by default.
pub const DEFAULT_ENV_ALLOW: &[&str] = &["PATH", "LANG", "LC_ALL", "TZ"];

/// Network access of the provider process.
///
/// Landlock filters TCP by port only, never by host: allowing port 443 allows
/// every host on port 443. See `docs/bots-sandbox.md`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum NetworkPolicy {
    /// No socket at all. The default.
    None,
    /// Outgoing TCP connections to the listed ports; nothing can listen.
    Tcp {
        ports: BTreeSet<u16>,
        /// Allow datagram sockets (name resolution needs them). They are not
        /// filtered by port.
        #[serde(default)]
        allow_udp: bool,
    },
}

/// Resource limits. Every field is required to be positive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceLimits {
    /// CPU time of the process, in seconds (`RLIMIT_CPU`).
    pub cpu_seconds: u64,
    /// Address space in bytes (`RLIMIT_AS`).
    pub memory_bytes: u64,
    /// Tasks (processes and threads) this tree may add on top of the ones the
    /// user already has when it starts (`RLIMIT_NPROC`, which the kernel
    /// counts per user id; the helper adds the current count).
    pub max_processes: u64,
    /// Largest file the process may write (`RLIMIT_FSIZE`).
    pub max_file_bytes: u64,
    /// Open file descriptors (`RLIMIT_NOFILE`).
    pub max_open_files: u64,
    /// Lifetime of the process, enforced by the launcher, in milliseconds.
    pub wall_clock_ms: u64,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        ResourceLimits {
            cpu_seconds: 600,
            memory_bytes: 2 * 1024 * 1024 * 1024,
            max_processes: 512,
            max_file_bytes: 64 * 1024 * 1024,
            max_open_files: 256,
            wall_clock_ms: 3_600_000,
        }
    }
}

impl ResourceLimits {
    pub fn wall_clock(&self) -> Duration {
        Duration::from_millis(self.wall_clock_ms)
    }

    fn all_positive(&self) -> bool {
        self.cpu_seconds > 0
            && self.memory_bytes > 0
            && self.max_processes > 0
            && self.max_file_bytes > 0
            && self.max_open_files > 0
            && self.wall_clock_ms > 0
    }

    fn min(&self, other: &ResourceLimits) -> ResourceLimits {
        ResourceLimits {
            cpu_seconds: self.cpu_seconds.min(other.cpu_seconds),
            memory_bytes: self.memory_bytes.min(other.memory_bytes),
            max_processes: self.max_processes.min(other.max_processes),
            max_file_bytes: self.max_file_bytes.min(other.max_file_bytes),
            max_open_files: self.max_open_files.min(other.max_open_files),
            wall_clock_ms: self.wall_clock_ms.min(other.wall_clock_ms),
        }
    }
}

/// What one provider process may do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxPolicy {
    /// The only directory the process may write. Also its working directory.
    pub workspace: PathBuf,
    /// Locations the process may read and execute.
    pub read_only: BTreeSet<PathBuf>,
    /// Locations no grant may cover or enter: the data directory of the
    /// server and the workspaces of other nodes.
    pub forbidden: BTreeSet<PathBuf>,
    /// Names of server environment variables the process may inherit.
    pub env_allow: BTreeSet<String>,
    /// Variables set to a fixed value (never secrets).
    pub env_set: BTreeMap<String, String>,
    pub network: NetworkPolicy,
    pub limits: ResourceLimits,
    /// Write guard of #266: the workspace becomes read only except a few
    /// sub-directories. `None` keeps the whole workspace writable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<WriteGuard>,
}

/// Why a policy was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    #[error("path {0} must be absolute and free of `..`")]
    BadPath(PathBuf),
    #[error("path {0} would give access to a forbidden location")]
    Forbidden(PathBuf),
    #[error("invalid environment variable name `{0}`")]
    BadEnvName(String),
    #[error("a network policy needs 1 to {MAX_PORTS} non-zero ports")]
    BadPorts,
    #[error("limits must be positive")]
    BadLimits,
    #[error("invalid write guard: {0}")]
    BadGuard(#[from] GuardError),
}

/// Why a child policy could not be merged under its parent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MergeError {
    #[error("the workspace of the child is not inside the workspace of the parent")]
    WorkspaceOutsideParent,
    #[error("merged policy is invalid: {0}")]
    Invalid(#[from] PolicyError),
}

/// A merged policy and the parts of the request that were cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub policy: SandboxPolicy,
    /// One line per part of the request that the parent does not allow.
    pub clamped: Vec<String>,
}

fn clean(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|c| !matches!(c, Component::ParentDir | Component::CurDir))
}

fn env_name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 64
}

fn inside_any(path: &Path, parents: impl IntoIterator<Item = impl AsRef<Path>>) -> bool {
    parents.into_iter().any(|p| path.starts_with(p.as_ref()))
}

impl SandboxPolicy {
    /// The default policy for a workspace: system paths read only, nothing
    /// forbidden yet, a small environment, no network, default limits.
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        let workspace = workspace.into();
        let mut env_set = BTreeMap::new();
        env_set.insert("HOME".to_string(), workspace.to_string_lossy().into_owned());
        env_set.insert(
            "TMPDIR".to_string(),
            workspace.to_string_lossy().into_owned(),
        );
        SandboxPolicy {
            workspace,
            read_only: DEFAULT_READ_ONLY.iter().map(PathBuf::from).collect(),
            forbidden: BTreeSet::new(),
            env_allow: DEFAULT_ENV_ALLOW.iter().map(|s| s.to_string()).collect(),
            env_set,
            network: NetworkPolicy::None,
            limits: ResourceLimits::default(),
            guard: None,
        }
    }

    /// Turn on the write guard (#266): the workspace root and the home
    /// directory are read only, only the guard's sub-directories are writable.
    pub fn with_write_guard(mut self, guard: WriteGuard) -> Self {
        self.guard = Some(guard);
        self
    }

    pub fn with_forbidden(mut self, path: impl Into<PathBuf>) -> Self {
        self.forbidden.insert(path.into());
        self
    }

    pub fn with_network(mut self, network: NetworkPolicy) -> Self {
        self.network = network;
        self
    }

    pub fn with_limits(mut self, limits: ResourceLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn with_read_only(mut self, path: impl Into<PathBuf>) -> Self {
        self.read_only.insert(path.into());
        self
    }

    /// A copy whose workspace is `workspace` (to be merged under this policy).
    pub fn narrowed_to(&self, workspace: impl Into<PathBuf>) -> Self {
        let mut child = self.clone();
        child.workspace = workspace.into();
        child
    }

    /// Check the policy. Paths are compared as written, so call this again on
    /// the resolved form (see `Launcher`) before trusting it.
    pub fn validate(&self) -> Result<(), PolicyError> {
        let all_paths = std::iter::once(&self.workspace)
            .chain(&self.read_only)
            .chain(&self.forbidden);
        for path in all_paths {
            if !clean(path) {
                return Err(PolicyError::BadPath(path.clone()));
            }
        }
        for forbidden in &self.forbidden {
            // A grant must not contain a forbidden path.
            if forbidden.starts_with(&self.workspace) {
                return Err(PolicyError::Forbidden(self.workspace.clone()));
            }
            for grant in &self.read_only {
                if forbidden.starts_with(grant) || grant.starts_with(forbidden) {
                    return Err(PolicyError::Forbidden(grant.clone()));
                }
            }
        }
        for name in self.env_allow.iter().chain(self.env_set.keys()) {
            if !env_name_ok(name) {
                return Err(PolicyError::BadEnvName(name.clone()));
            }
        }
        if let NetworkPolicy::Tcp { ports, .. } = &self.network {
            if ports.is_empty() || ports.len() > MAX_PORTS || ports.contains(&0) {
                return Err(PolicyError::BadPorts);
            }
        }
        if !self.limits.all_positive() {
            return Err(PolicyError::BadLimits);
        }
        if let Some(guard) = &self.guard {
            guard.validate()?;
        }
        Ok(())
    }
}

/// Merge a request under a parent policy. The result never allows more than
/// the parent does, whatever the request says:
///
/// - the workspace must be the parent's or inside it (else an error);
/// - each read-only path is kept only when it lies inside a read-only path or
///   the workspace of the parent;
/// - environment names are intersected; a fixed variable is kept only when the
///   parent also names it (its value comes from the request);
/// - the network can only go from TCP to none, or to fewer ports, and UDP is
///   kept only when both allow it;
/// - every limit is the smaller of the two;
/// - forbidden locations are the union.
pub fn merge(parent: &SandboxPolicy, request: &SandboxPolicy) -> Result<Merged, MergeError> {
    let mut clamped = Vec::new();
    if !request.workspace.starts_with(&parent.workspace) {
        return Err(MergeError::WorkspaceOutsideParent);
    }
    let mut read_only = BTreeSet::new();
    for path in &request.read_only {
        let allowed =
            inside_any(path, parent.read_only.iter()) || path.starts_with(&parent.workspace);
        if allowed {
            read_only.insert(path.clone());
        } else {
            clamped.push(format!("read-only path {} dropped", path.display()));
        }
    }
    let env_allow: BTreeSet<String> = request
        .env_allow
        .intersection(&parent.env_allow)
        .cloned()
        .collect();
    for name in request.env_allow.difference(&parent.env_allow) {
        clamped.push(format!("environment variable {name} dropped"));
    }
    let mut env_set = BTreeMap::new();
    for (name, value) in &request.env_set {
        if parent.env_set.contains_key(name) || parent.env_allow.contains(name) {
            env_set.insert(name.clone(), value.clone());
        } else {
            clamped.push(format!("fixed variable {name} dropped"));
        }
    }
    let network = match (&parent.network, &request.network) {
        (NetworkPolicy::None, NetworkPolicy::Tcp { .. }) => {
            clamped.push("network access dropped".into());
            NetworkPolicy::None
        }
        (NetworkPolicy::None, _) | (_, NetworkPolicy::None) => NetworkPolicy::None,
        (
            NetworkPolicy::Tcp {
                ports: parent_ports,
                allow_udp: parent_udp,
            },
            NetworkPolicy::Tcp { ports, allow_udp },
        ) => {
            let kept: BTreeSet<u16> = ports.intersection(parent_ports).copied().collect();
            if kept.len() != ports.len() {
                clamped.push("some TCP ports dropped".into());
            }
            if *allow_udp && !*parent_udp {
                clamped.push("datagram sockets dropped".into());
            }
            if kept.is_empty() {
                NetworkPolicy::None
            } else {
                NetworkPolicy::Tcp {
                    ports: kept,
                    allow_udp: *allow_udp && *parent_udp,
                }
            }
        }
    };
    let policy = SandboxPolicy {
        workspace: request.workspace.clone(),
        read_only,
        forbidden: parent
            .forbidden
            .union(&request.forbidden)
            .cloned()
            .collect(),
        env_allow,
        env_set,
        network,
        limits: parent.limits.min(&request.limits),
        guard: match (&parent.guard, &request.guard) {
            (None, requested) => requested.clone(),
            // A guard is never dropped below a guarded parent.
            (Some(parent_guard), None) => {
                clamped.push("write guard kept".into());
                Some(parent_guard.clone())
            }
            (Some(parent_guard), Some(requested)) => {
                let tightened = parent_guard.tighten(requested);
                if tightened != *requested {
                    clamped.push("write guard tightened".into());
                }
                Some(tightened)
            }
        },
    };
    policy.validate()?;
    Ok(Merged { policy, clamped })
}

/// True when every right of `child` is a right of `parent`. The tests use it
/// to prove that [`merge`] cannot widen.
pub fn is_within(child: &SandboxPolicy, parent: &SandboxPolicy) -> bool {
    let network_ok = match (&child.network, &parent.network) {
        (NetworkPolicy::None, _) => true,
        (NetworkPolicy::Tcp { .. }, NetworkPolicy::None) => false,
        (
            NetworkPolicy::Tcp { ports, allow_udp },
            NetworkPolicy::Tcp {
                ports: parent_ports,
                allow_udp: parent_udp,
            },
        ) => ports.is_subset(parent_ports) && (!allow_udp || *parent_udp),
    };
    let l = &child.limits;
    let p = &parent.limits;
    child.workspace.starts_with(&parent.workspace)
        && child.read_only.iter().all(|path| {
            inside_any(path, parent.read_only.iter()) || path.starts_with(&parent.workspace)
        })
        && child.env_allow.is_subset(&parent.env_allow)
        && child
            .env_set
            .keys()
            .all(|k| parent.env_set.contains_key(k) || parent.env_allow.contains(k))
        && parent.forbidden.is_subset(&child.forbidden)
        && match (&child.guard, &parent.guard) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(c), Some(p)) => c.is_within(p),
        }
        && network_ok
        && l.cpu_seconds <= p.cpu_seconds
        && l.memory_bytes <= p.memory_bytes
        && l.max_processes <= p.max_processes
        && l.max_file_bytes <= p.max_file_bytes
        && l.max_open_files <= p.max_open_files
        && l.wall_clock_ms <= p.wall_clock_ms
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent() -> SandboxPolicy {
        let mut p = SandboxPolicy::new("/work/a")
            .with_forbidden("/data/store")
            .with_network(NetworkPolicy::Tcp {
                ports: [443, 8443].into(),
                allow_udp: false,
            });
        p.limits.cpu_seconds = 100;
        p
    }

    #[test]
    fn defaults_are_valid_and_closed() {
        let p = SandboxPolicy::new("/work/a");
        p.validate().unwrap();
        assert_eq!(p.network, NetworkPolicy::None);
        assert!(p.read_only.contains(Path::new("/usr")));
        assert_eq!(p.env_set["HOME"], "/work/a");
    }

    #[test]
    fn relative_and_dotdot_paths_are_refused() {
        assert!(SandboxPolicy::new("work").validate().is_err());
        assert!(SandboxPolicy::new("/work/../etc").validate().is_err());
        assert!(SandboxPolicy::new("/work")
            .with_read_only("/x/../y")
            .validate()
            .is_err());
    }

    #[test]
    fn grants_cannot_cover_or_enter_forbidden_paths() {
        let p = SandboxPolicy::new("/data").with_forbidden("/data/store");
        assert!(matches!(p.validate(), Err(PolicyError::Forbidden(_))));
        let p = SandboxPolicy::new("/work")
            .with_forbidden("/data/store")
            .with_read_only("/data");
        assert!(matches!(p.validate(), Err(PolicyError::Forbidden(_))));
        let p = SandboxPolicy::new("/work")
            .with_forbidden("/data/store")
            .with_read_only("/data/store/inner");
        assert!(matches!(p.validate(), Err(PolicyError::Forbidden(_))));
        SandboxPolicy::new("/work")
            .with_forbidden("/data/store")
            .with_read_only("/data/other")
            .validate()
            .unwrap();
        // A workspace beside the forbidden path is fine.
        SandboxPolicy::new("/data/ws/a")
            .with_forbidden("/data/store")
            .validate()
            .unwrap();
    }

    #[test]
    fn bad_env_names_ports_and_limits_are_refused() {
        let mut p = SandboxPolicy::new("/w");
        p.env_allow.insert("A=B".into());
        assert!(matches!(p.validate(), Err(PolicyError::BadEnvName(_))));
        let p = SandboxPolicy::new("/w").with_network(NetworkPolicy::Tcp {
            ports: BTreeSet::new(),
            allow_udp: false,
        });
        assert_eq!(p.validate(), Err(PolicyError::BadPorts));
        let p = SandboxPolicy::new("/w").with_network(NetworkPolicy::Tcp {
            ports: [0].into(),
            allow_udp: false,
        });
        assert_eq!(p.validate(), Err(PolicyError::BadPorts));
        let mut p = SandboxPolicy::new("/w");
        p.limits.cpu_seconds = 0;
        assert_eq!(p.validate(), Err(PolicyError::BadLimits));
    }

    #[test]
    fn json_round_trip() {
        let p = parent();
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<SandboxPolicy>(&text).unwrap(), p);
        assert!(serde_json::from_str::<SandboxPolicy>(r#"{"workspace":"/w","extra":1}"#).is_err());
    }

    #[test]
    fn merging_the_same_policy_changes_nothing() {
        let p = parent();
        let merged = merge(&p, &p).unwrap();
        assert_eq!(merged.policy, p);
        assert!(merged.clamped.is_empty());
    }

    #[test]
    fn a_child_can_tighten() {
        let p = parent();
        let mut c = p.narrowed_to("/work/a/node1");
        c.read_only = [PathBuf::from("/usr")].into();
        c.network = NetworkPolicy::Tcp {
            ports: [443].into(),
            allow_udp: false,
        };
        c.limits.cpu_seconds = 10;
        c.env_allow = ["PATH".to_string()].into();
        let m = merge(&p, &c).unwrap();
        assert_eq!(m.policy.workspace, Path::new("/work/a/node1"));
        assert_eq!(m.policy.read_only.len(), 1);
        assert_eq!(m.policy.limits.cpu_seconds, 10);
        assert!(is_within(&m.policy, &p));
    }

    #[test]
    fn a_child_cannot_leave_the_parent_workspace() {
        let p = parent();
        for other in ["/work/b", "/work", "/work/ab", "/"] {
            assert_eq!(
                merge(&p, &p.narrowed_to(other)),
                Err(MergeError::WorkspaceOutsideParent),
                "{other}"
            );
        }
    }

    #[test]
    fn a_child_cannot_widen_the_filesystem() {
        let p = parent();
        let mut c = p.clone();
        c.read_only.insert("/home".into());
        c.read_only.insert("/data".into());
        c.read_only.insert("/work".into());
        let m = merge(&p, &c).unwrap();
        assert!(!m.policy.read_only.contains(Path::new("/home")));
        assert!(!m.policy.read_only.contains(Path::new("/data")));
        assert!(!m.policy.read_only.contains(Path::new("/work")));
        assert_eq!(m.clamped.len(), 3);
        assert!(is_within(&m.policy, &p));
    }

    #[test]
    fn a_child_cannot_drop_a_forbidden_path() {
        let p = parent();
        let mut c = p.clone();
        c.forbidden.clear();
        let m = merge(&p, &c).unwrap();
        assert!(m.policy.forbidden.contains(Path::new("/data/store")));
    }

    #[test]
    fn a_child_cannot_widen_the_environment() {
        let p = parent();
        let mut c = p.clone();
        c.env_allow.insert("SOME_SECRET_NAME".into());
        c.env_set.insert("EXTRA".into(), "1".into());
        let m = merge(&p, &c).unwrap();
        assert!(!m.policy.env_allow.contains("SOME_SECRET_NAME"));
        assert!(!m.policy.env_set.contains_key("EXTRA"));
        assert!(is_within(&m.policy, &p));
    }

    #[test]
    fn a_child_cannot_widen_the_network() {
        let closed = SandboxPolicy::new("/work/a");
        let mut c = closed.clone();
        c.network = NetworkPolicy::Tcp {
            ports: [443].into(),
            allow_udp: true,
        };
        assert_eq!(
            merge(&closed, &c).unwrap().policy.network,
            NetworkPolicy::None
        );

        let p = parent();
        let mut c = p.clone();
        c.network = NetworkPolicy::Tcp {
            ports: [443, 22, 80].into(),
            allow_udp: true,
        };
        let m = merge(&p, &c).unwrap();
        assert_eq!(
            m.policy.network,
            NetworkPolicy::Tcp {
                ports: [443].into(),
                allow_udp: false
            }
        );
        c.network = NetworkPolicy::Tcp {
            ports: [22].into(),
            allow_udp: false,
        };
        assert_eq!(merge(&p, &c).unwrap().policy.network, NetworkPolicy::None);
        c.network = NetworkPolicy::None;
        assert_eq!(merge(&p, &c).unwrap().policy.network, NetworkPolicy::None);
    }

    #[test]
    fn a_child_cannot_raise_a_limit() {
        let p = parent();
        let mut c = p.clone();
        c.limits = ResourceLimits {
            cpu_seconds: u64::MAX,
            memory_bytes: u64::MAX,
            max_processes: u64::MAX,
            max_file_bytes: u64::MAX,
            max_open_files: u64::MAX,
            wall_clock_ms: u64::MAX,
        };
        let m = merge(&p, &c).unwrap();
        assert_eq!(m.policy.limits, p.limits);
        c.limits.cpu_seconds = 5;
        assert_eq!(merge(&p, &c).unwrap().policy.limits.cpu_seconds, 5);
    }

    #[test]
    fn merge_is_never_wider_than_the_parent_over_many_requests() {
        // A deterministic sweep over combinations, standing in for a property test.
        let p = parent();
        let workspaces = ["/work/a", "/work/a/x", "/work/b"];
        let paths = ["/usr", "/usr/lib", "/etc", "/work/a/x", "/data/store", "/"];
        let nets = [
            NetworkPolicy::None,
            NetworkPolicy::Tcp {
                ports: [443].into(),
                allow_udp: true,
            },
            NetworkPolicy::Tcp {
                ports: [80, 443, 8443].into(),
                allow_udp: false,
            },
        ];
        for ws in workspaces {
            for path in paths {
                for net in &nets {
                    for names in [&["PATH"][..], &["PATH", "HOME", "X"][..], &[][..]] {
                        let mut c = p.narrowed_to(ws);
                        c.read_only = [PathBuf::from(path)].into();
                        c.network = net.clone();
                        c.env_allow = names.iter().map(|s| s.to_string()).collect();
                        c.limits.wall_clock_ms = u64::MAX;
                        if let Ok(m) = merge(&p, &c) {
                            assert!(is_within(&m.policy, &p), "{ws} {path} {net:?} {names:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn merging_twice_equals_merging_once() {
        let p = parent();
        let mut c = p.narrowed_to("/work/a/n");
        c.limits.cpu_seconds = 7;
        let once = merge(&p, &c).unwrap().policy;
        let twice = merge(&p, &once).unwrap().policy;
        assert_eq!(once, twice);
    }
}
