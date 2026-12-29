// SPDX-License-Identifier: AGPL-3.0-only
//! Configuration section of the bots module.

/// Environment variable that switches the module on at run time.
pub const ENV_ENABLED: &str = "ARCULA_BOTS";

/// Provider given to the bot of a space that has no setting of its own.
pub const ENV_DEFAULT_PROVIDER: &str = "ARCULA_BOTS_DEFAULT_PROVIDER";
/// Folder whose own laws and truths apply to every folder (the general folder).
pub const ENV_GENERAL_SPACE: &str = "ARCULA_BOTS_GENERAL_SPACE";
pub const DEFAULT_PROVIDER: &str = "demo";
pub const DEFAULT_GENERAL_SPACE: &str = "assistants";

/// Settings of the bots module. Every field has an off or neutral default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotsConfig {
    /// Whether the module is active. Off by default, even when compiled in.
    pub enabled: bool,
    /// Provider of a bot with no setting: the demo provider unless configured.
    pub default_provider: String,
    /// Name of the general folder. Without a folder of that name, there is no general scope.
    pub general_space: String,
}

impl Default for BotsConfig {
    fn default() -> Self {
        BotsConfig {
            enabled: false,
            default_provider: DEFAULT_PROVIDER.to_string(),
            general_space: DEFAULT_GENERAL_SPACE.to_string(),
        }
    }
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
        let text = |name: &str, default: &str| {
            lookup(name).map(|value| value.trim().to_string()).filter(|value| !value.is_empty()).unwrap_or_else(|| default.to_string())
        };
        BotsConfig {
            enabled,
            default_provider: text(ENV_DEFAULT_PROVIDER, DEFAULT_PROVIDER),
            general_space: text(ENV_GENERAL_SPACE, DEFAULT_GENERAL_SPACE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(value: Option<&'static str>) -> BotsConfig {
        BotsConfig::from_lookup(|name| {
            if name == ENV_ENABLED {
                value.map(str::to_string)
            } else {
                None
            }
        })
    }

    #[test]
    fn off_when_unset() {
        assert!(!with(None).enabled);
        assert_eq!(with(None), BotsConfig::default());
    }

    #[test]
    fn provider_and_general_folder_have_neutral_defaults_and_can_be_set() {
        let set = BotsConfig::from_lookup(|name| match name {
            ENV_DEFAULT_PROVIDER => Some(" other ".into()),
            ENV_GENERAL_SPACE => Some("central".into()),
            _ => None,
        });
        assert_eq!((set.default_provider.as_str(), set.general_space.as_str()), ("other", "central"));
        let unset = with(None);
        assert_eq!((unset.default_provider.as_str(), unset.general_space.as_str()), ("demo", "assistants"));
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
