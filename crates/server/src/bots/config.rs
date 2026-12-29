// SPDX-License-Identifier: AGPL-3.0-only
//! Configuration section of the bots module.

/// Environment variable that switches the module on at run time.
pub const ENV_ENABLED: &str = "ARCULA_BOTS";

/// Settings of the bots module. Every field has an off or empty default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotsConfig {
    /// Whether the module is active. Off by default, even when compiled in.
    pub enabled: bool,
}

impl BotsConfig {
    /// Read the section from the process environment.
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Read the section from any source of variables (tests use a map).
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let enabled = lookup(ENV_ENABLED)
            .map(|value| {
                matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                )
            })
            .unwrap_or(false);
        BotsConfig { enabled }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(value: Option<&'static str>) -> BotsConfig {
        BotsConfig::from_lookup(|name| {
            assert_eq!(name, ENV_ENABLED);
            value.map(str::to_string)
        })
    }

    #[test]
    fn off_when_unset() {
        assert!(!with(None).enabled);
        assert_eq!(with(None), BotsConfig::default());
    }

    #[test]
    fn on_only_for_an_explicit_yes() {
        for value in ["1", "true", " TRUE ", "yes", "on"] {
            assert!(with(Some(value)).enabled, "{value}");
        }
        for value in ["", "0", "false", "off", "no", "maybe"] {
            assert!(!with(Some(value)).enabled, "{value}");
        }
    }
}
