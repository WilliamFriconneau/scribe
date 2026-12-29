// SPDX-License-Identifier: AGPL-3.0-only
//! Version probe and version policy of a command line agent (#256).
//!
//! Agent CLIs release often and change their output. Each dialect knows the
//! range it was written and tested for. The probe reads the version printed
//! by `--version` and the policy decides: start, start with a warning, or
//! refuse.

use std::cmp::Ordering;

/// A `major.minor.patch` version. Anything after the patch number is ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Version {
            major,
            minor,
            patch,
        }
    }

    /// Parse a plain version string such as `1.10.0`.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.trim().trim_start_matches('v').splitn(3, '.');
        let major = digits(parts.next()?)?;
        let minor = digits(parts.next()?)?;
        let patch = digits(parts.next()?)?;
        Some(Version::new(major, minor, patch))
    }

    /// Find the first version in the output of `--version`
    /// (`1.10.0`, `2.1.322 (Claude Code)`).
    pub fn find(output: &str) -> Option<Version> {
        output
            .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
            .find_map(Version::parse)
    }
}

/// Leading digits of a component (`0-beta` reads as 0). Refuses empty and huge.
fn digits(part: &str) -> Option<u64> {
    let end = part
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(part.len());
    if end == 0 || end > 9 {
        return None;
    }
    part[..end].parse().ok()
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// What the owner asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyMode {
    /// Start any version at least the minimum; warn when newer than tested.
    Warn,
    /// Refuse a version newer than the last tested one.
    RefuseNewer,
    /// Only this exact version.
    Pin(Version),
}

/// The range a dialect supports.
#[derive(Clone, Copy, Debug)]
pub struct Range {
    /// Oldest version with every flag and feature the dialect relies on,
    /// among them the switches that turn native memory off (#266).
    pub minimum: Version,
    /// Newest version the contract fixtures were recorded or checked against.
    pub tested: Version,
}

/// Outcome of the check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Inside the tested range.
    Supported,
    /// Newer than the tested version: starts, degrades safely, and warns.
    Newer { tested: Version },
    /// Not allowed to start.
    Refused(String),
}

pub fn check(found: Version, range: Range, mode: PolicyMode) -> Verdict {
    if found < range.minimum {
        return Verdict::Refused(format!(
            "version {found} is older than {}, the oldest version with the flags this provider needs",
            range.minimum
        ));
    }
    if let PolicyMode::Pin(pin) = mode {
        if found != pin {
            return Verdict::Refused(format!("version {found} is not the pinned version {pin}"));
        }
        return if found > range.tested {
            Verdict::Newer {
                tested: range.tested,
            }
        } else {
            Verdict::Supported
        };
    }
    if found > range.tested {
        return match mode {
            PolicyMode::RefuseNewer => Verdict::Refused(format!(
                "version {found} is newer than {}, the last tested version",
                range.tested
            )),
            _ => Verdict::Newer {
                tested: range.tested,
            },
        };
    }
    Verdict::Supported
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: Range = Range {
        minimum: Version::new(1, 10, 0),
        tested: Version::new(1, 10, 0),
    };

    #[test]
    fn versions_are_found_in_real_output() {
        assert_eq!(Version::find("1.10.0\n"), Some(Version::new(1, 10, 0)));
        assert_eq!(
            Version::find("2.1.322 (Claude Code)"),
            Some(Version::new(2, 1, 322))
        );
        assert_eq!(Version::find("v3.0.1-beta.2"), Some(Version::new(3, 0, 1)));
        assert_eq!(Version::find("no version here"), None);
        assert_eq!(Version::find("1.2"), None);
        assert!(Version::new(1, 9, 9) < Version::new(1, 10, 0));
    }

    #[test]
    fn the_policy_decides() {
        assert_eq!(
            check(Version::new(1, 10, 0), RANGE, PolicyMode::Warn),
            Verdict::Supported
        );
        assert!(matches!(
            check(Version::new(1, 9, 1), RANGE, PolicyMode::Warn),
            Verdict::Refused(_)
        ));
        assert!(matches!(
            check(Version::new(1, 11, 0), RANGE, PolicyMode::Warn),
            Verdict::Newer { .. }
        ));
        assert!(matches!(
            check(Version::new(1, 11, 0), RANGE, PolicyMode::RefuseNewer),
            Verdict::Refused(_)
        ));
        let pin = PolicyMode::Pin(Version::new(1, 10, 0));
        assert_eq!(
            check(Version::new(1, 10, 0), RANGE, pin),
            Verdict::Supported
        );
        assert!(matches!(
            check(Version::new(1, 11, 0), RANGE, pin),
            Verdict::Refused(_)
        ));
    }
}
