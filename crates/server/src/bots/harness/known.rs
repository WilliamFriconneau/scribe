// SPDX-License-Identifier: AGPL-3.0-only
//! The catalogue of known harnesses and their pinned installers.
//!
//! The data is `assets/harness/known.json` plus one lock file per pinned
//! version (`assets/harness/locks/`). Everything in it comes from the official npm
//! registry: the integrity of the root package, the publication time and the
//! lock file with the integrity of every package of the tree. A person reviews a
//! change to these files (`scripts/harness_pins.py` produces them); the server
//! never edits them and never installs a version that is not listed.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const CATALOGUE: &str = include_str!("../../../assets/harness/known.json");

const LOCKS: &[(&str, &str)] = &[
    ("locks/pi-1.10.0.json", include_str!("../../../assets/harness/locks/pi-1.10.0.json")),
    ("locks/opencode-2.5.1.json", include_str!("../../../assets/harness/locks/opencode-2.5.1.json")),
    ("locks/claude-2.1.322.json", include_str!("../../../assets/harness/locks/claude-2.1.322.json")),
    ("locks/codex-0.177.4.json", include_str!("../../../assets/harness/locks/codex-0.177.4.json")),
];

/// The only host a download may come from.
pub const REGISTRY_HOST: &str = "registry.npmjs.org";

#[derive(Debug, Clone, Deserialize)]
pub struct Catalogue {
    pub registry: String,
    /// A version younger than this is never offered.
    pub min_age_days: i64,
    pub harnesses: Vec<HarnessDef>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HarnessDef {
    pub id: String,
    /// The provider kind of the registry that runs it.
    pub kind: String,
    pub name: String,
    pub summary: String,
    pub package: String,
    pub license: String,
    pub repository: String,
    pub homepage: String,
    pub docs: Vec<String>,
    /// Node.js range the program needs on `PATH`, when it is a script.
    pub needs_node: Option<String>,
    /// Lock path of the root package.
    pub root: String,
    /// Executable candidates per platform, relative to the version directory.
    pub executables: BTreeMap<String, Vec<String>>,
    pub versions: Vec<VersionDef>,
    /// `api_key`, `subscription`, `file_import`.
    pub accounts: Vec<String>,
    pub efforts: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Size {
    pub bytes: u64,
    pub packages: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionDef {
    pub version: String,
    pub published_at: String,
    /// `sha512-<base64>` of the root package tarball, as the registry publishes it.
    pub integrity: String,
    pub tarball: String,
    pub lock: String,
    /// The lock file itself, for tests that bring their own catalogue; the shipped one names a file.
    #[serde(default)]
    pub lock_json: Option<String>,
    pub sizes: BTreeMap<String, Size>,
    /// The version the contract tests of the providers were written against.
    pub tested: bool,
}

/// A lock file in the compact form `scripts/harness_pins.py` writes: for each install path the
/// version as its dot separated parts, the address with `{v}` where the version goes, the sha512
/// integrity and the platform fields of npm (`os`, `cpu`, `libc`).
#[derive(Debug, Clone, Deserialize)]
pub struct LockFile {
    pub packages: BTreeMap<String, LockEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LockEntry {
    #[serde(rename = "v")]
    version_parts: Vec<String>,
    #[serde(rename = "u")]
    url: String,
    #[serde(rename = "i")]
    pub integrity: String,
    #[serde(default)]
    pub os: Vec<String>,
    #[serde(default)]
    pub cpu: Vec<String>,
    #[serde(default)]
    pub libc: Vec<String>,
}

impl LockEntry {
    pub fn version(&self) -> String {
        self.version_parts.join(".")
    }

    pub fn resolved(&self) -> String {
        self.url.replace("{v}", &self.version())
    }
}

/// One package to download for a platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// Path of the install, such as `node_modules/a/node_modules/b`.
    pub path: String,
    pub name: String,
    pub version: String,
    pub url: String,
    pub integrity: String,
}

pub fn catalogue() -> &'static Catalogue {
    static CELL: OnceLock<Catalogue> = OnceLock::new();
    CELL.get_or_init(|| serde_json::from_str(CATALOGUE).expect("the harness catalogue is valid JSON"))
}

impl Catalogue {
    pub fn harness(&self, id: &str) -> Option<&HarnessDef> {
        self.harnesses.iter().find(|h| h.id == id)
    }
}

impl HarnessDef {
    pub fn version(&self, version: &str) -> Option<&VersionDef> {
        self.versions.iter().find(|v| v.version == version)
    }

    /// The newest listed version that is old enough at `now` (unix seconds).
    pub fn newest_eligible(&self, min_age_days: i64, now: i64) -> Option<&VersionDef> {
        self.versions
            .iter()
            .filter(|v| v.age_days(now).is_some_and(|age| age >= min_age_days))
            .max_by_key(|v| crate::bots::provider::cli::version::Version::parse(&v.version).map(|p| (p.major, p.minor, p.patch)))
    }
}

impl VersionDef {
    pub fn published_unix(&self) -> Option<i64> {
        chrono::DateTime::parse_from_rfc3339(&self.published_at).ok().map(|t| t.timestamp())
    }

    /// Whole days since the publication, `None` when the date does not parse.
    pub fn age_days(&self, now: i64) -> Option<i64> {
        self.published_unix().map(|t| (now - t).div_euclid(86_400))
    }

    pub fn lock(&self) -> Result<LockFile, String> {
        let text = match &self.lock_json {
            Some(text) => text.as_str(),
            None => LOCKS
                .iter()
                .find(|(path, _)| *path == self.lock)
                .map(|(_, text)| *text)
                .ok_or_else(|| format!("lock file {} is not embedded", self.lock))?,
        };
        serde_json::from_str(text).map_err(|e| format!("lock file {}: {e}", self.lock))
    }

    /// The packages to download for a platform (`linux-x64`, `linux-arm64`):
    /// those whose `os`, `cpu` and `libc` fields match, without the musl and
    /// the root variants that a glibc machine never loads.
    pub fn packages(&self, platform: &str) -> Result<Vec<Package>, String> {
        let (os, cpu) = platform.split_once('-').ok_or("bad platform")?;
        let lock = self.lock()?;
        let mut out = Vec::new();
        for (path, entry) in &lock.packages {
            if !entry.os.is_empty() && !entry.os.iter().any(|o| o == os) {
                continue;
            }
            if !entry.cpu.is_empty() && !entry.cpu.iter().any(|c| c == cpu) {
                continue;
            }
            let musl_only = !entry.libc.is_empty() && !entry.libc.iter().any(|l| l == "glibc");
            if musl_only || path.ends_with("-musl") {
                continue;
            }
            let name = path.rsplit_once("node_modules/").map_or(path.as_str(), |(_, n)| n).to_string();
            out.push(Package { path: path.clone(), name, version: entry.version(), url: entry.resolved(), integrity: entry.integrity.clone() });
        }
        Ok(out)
    }
}

/// The platform of this machine, when the catalogue has installers for it.
pub fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        _ => None,
    }
}

/// Check the whole catalogue: every package comes over HTTPS from the registry
/// host with a sha512 integrity, the root entry carries the pinned integrity
/// and version, and every date parses. Used by a test and before an install.
pub fn validate(catalogue: &Catalogue) -> Result<(), String> {
    for harness in &catalogue.harnesses {
        if harness.versions.is_empty() {
            return Err(format!("{}: no version", harness.id));
        }
        for version in &harness.versions {
            let id = format!("{} {}", harness.id, version.version);
            if version.published_unix().is_none() {
                return Err(format!("{id}: bad publication date"));
            }
            if !version.integrity.starts_with("sha512-") {
                return Err(format!("{id}: integrity is not sha512"));
            }
            let lock = version.lock().map_err(|e| format!("{id}: {e}"))?;
            let root = lock.packages.get(&harness.root).ok_or_else(|| format!("{id}: root missing from lock"))?;
            if root.version() != version.version || root.integrity != version.integrity {
                return Err(format!("{id}: the lock does not match the pinned root"));
            }
            if root.resolved() != version.tarball {
                return Err(format!("{id}: tarball differs from the lock"));
            }
            for (path, entry) in &lock.packages {
                let url = entry.resolved();
                let parsed = url::Url::parse(&url).map_err(|_| format!("{id}: {path} has a bad URL"))?;
                if parsed.scheme() != "https" || parsed.host_str() != Some(REGISTRY_HOST) {
                    return Err(format!("{id}: {path} does not come from the registry over HTTPS"));
                }
                if !entry.integrity.starts_with("sha512-") {
                    return Err(format!("{id}: {path} has no sha512 integrity"));
                }
            }
            for platform in ["linux-x64", "linux-arm64"] {
                let packages = version.packages(platform).map_err(|e| format!("{id}: {e}"))?;
                let size = version.sizes.get(platform).ok_or_else(|| format!("{id}: no size for {platform}"))?;
                if packages.len() != size.packages as usize {
                    return Err(format!("{id}: {platform} has {} packages, the catalogue says {}", packages.len(), size.packages));
                }
                if !packages.iter().any(|p| p.path == harness.root) {
                    return Err(format!("{id}: {platform} does not install the root package"));
                }
                if harness.executables.get(platform).is_none_or(Vec::is_empty) {
                    return Err(format!("{id}: no executable for {platform}"));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_catalogue_is_consistent_and_official() {
        validate(catalogue()).unwrap();
        let ids: Vec<&str> = catalogue().harnesses.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["pi", "opencode", "claude", "codex"]);
        assert_eq!(catalogue().registry, "https://registry.npmjs.org/");
    }

    #[test]
    fn every_pinned_version_was_at_least_two_weeks_old_when_pinned() {
        // The newest date of the shipped pins is 2026-12-12: the check runs on
        // the day of the pin (30 December 2026) and later.
        let pinned_on = chrono::DateTime::parse_from_rfc3339("2026-12-30T00:00:00Z").unwrap().timestamp();
        for harness in &catalogue().harnesses {
            for version in &harness.versions {
                assert!(
                    version.age_days(pinned_on).unwrap() >= catalogue().min_age_days,
                    "{} {} was too young",
                    harness.id,
                    version.version
                );
            }
        }
    }

    #[test]
    fn a_young_version_is_never_the_eligible_one() {
        let mut harness = catalogue().harness("pi").unwrap().clone();
        let mut young = harness.versions[0].clone();
        young.version = "9.9.9".into();
        young.published_at = "2026-12-29T00:00:00Z".into();
        harness.versions.push(young);
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-30T00:00:00Z").unwrap().timestamp();
        assert_eq!(harness.newest_eligible(14, now).unwrap().version, "1.10.0");
        let later = now + 15 * 86_400;
        assert_eq!(harness.newest_eligible(14, later).unwrap().version, "9.9.9");
    }

    #[test]
    fn platform_selection_skips_other_systems_and_musl() {
        let opencode = catalogue().harness("opencode").unwrap().versions[0].packages("linux-x64").unwrap();
        let paths: Vec<&str> = opencode.iter().map(|p| p.path.as_str()).collect();
        assert!(paths.contains(&"node_modules/@opencode/cli-linux-x64"));
        assert!(!paths.iter().any(|p| p.contains("darwin") || p.contains("windows") || p.ends_with("-musl")));
    }
}
