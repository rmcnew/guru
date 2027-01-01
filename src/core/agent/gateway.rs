//! Gateways for agents' models (plan more-agents D11, D14): services, such as OpenRouter,
//! that serve many providers' models behind one account and key.
//!
//! A gateway is not an agent, and guru calls no model itself: an agent that uses a gateway
//! gets the environment variables that point its program there, with the key from
//! `[gateways.<name>]` and the agent's `model`. Which variables those are depends on the
//! program, its [`GatewayStyle`], which only presets set.

use std::fmt;

use contracts::*;

/// A gateway guru knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gateway {
    /// OpenRouter (`https://openrouter.ai`).
    OpenRouter,
}

impl Gateway {
    /// Every gateway, in the order messages list them.
    pub const ALL: &'static [Self] = &[Self::OpenRouter];

    /// The name `gateway` and `[gateways.<name>]` take.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
        }
    }

    /// The name people know it by, as the picker of agents shows it.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
        }
    }

    /// The gateway with this name.
    ///
    /// # Examples
    ///
    /// ```
    /// use guru::core::agent::gateway::Gateway;
    ///
    /// assert_eq!(Gateway::from_name("openrouter"), Some(Gateway::OpenRouter));
    /// assert_eq!(Gateway::from_name("elsewhere"), None);
    /// ```
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|g| g.name() == name)
    }

    /// The address of its Anthropic-compatible API, to which a client adds `/v1/messages`.
    #[must_use]
    pub const fn anthropic_url(self) -> &'static str {
        match self {
            Self::OpenRouter => "https://openrouter.ai/api",
        }
    }

    /// The address of its OpenAI-compatible API.
    #[must_use]
    pub const fn openai_url(self) -> &'static str {
        match self {
            Self::OpenRouter => "https://openrouter.ai/api/v1",
        }
    }
}

impl fmt::Display for Gateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// How a program is pointed at a gateway: which environment variables it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GatewayStyle {
    /// Programs built on Anthropic's SDKs, such as the Claude adapter (`claude-agent-acp`):
    /// `ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN`, an empty `ANTHROPIC_API_KEY`, and the
    /// `ANTHROPIC_DEFAULT_*_MODEL` variables.
    Anthropic,
}

/// An agent's use of a gateway: which one, the model, and whether the gateway has a key.
/// It holds no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayUse {
    /// The gateway.
    pub gateway: Gateway,
    /// The model the agent asks the gateway for, if the configuration names one.
    pub model: Option<String>,
    /// Whether `[gateways.<name>]` has a key: an agent whose gateway has none does not start.
    pub key_set: bool,
}

/// The gateways' keys, from `[gateways.<name>]`. Its `Debug` shows which gateways have a key,
/// never the key.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct GatewaysConfig {
    openrouter: Option<String>,
}

impl fmt::Debug for GatewaysConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = |key: &Option<String>| if key.is_some() { "<set>" } else { "<unset>" };
        f.debug_struct("GatewaysConfig")
            .field("openrouter", &set(&self.openrouter))
            .finish()
    }
}

impl GatewaysConfig {
    /// No gateway has a key.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The same, with `key` for `gateway`; an empty key is no key.
    ///
    /// # Examples
    ///
    /// ```
    /// use guru::core::agent::gateway::{Gateway, GatewaysConfig};
    ///
    /// let gateways = GatewaysConfig::new().with_key(Gateway::OpenRouter, "sk-or-v1-abc");
    /// assert_eq!(gateways.key(Gateway::OpenRouter), Some("sk-or-v1-abc"));
    /// assert!(!format!("{gateways:?}").contains("abc"));
    /// ```
    #[must_use]
    pub fn with_key(mut self, gateway: Gateway, key: &str) -> Self {
        let key = (!key.is_empty()).then(|| key.to_string());
        match gateway {
            Gateway::OpenRouter => self.openrouter = key,
        }
        self
    }

    /// The key of `gateway`, if the configuration gives one.
    #[must_use]
    pub fn key(&self, gateway: Gateway) -> Option<&str> {
        match gateway {
            Gateway::OpenRouter => self.openrouter.as_deref(),
        }
    }
}

/// Whether `name` is a plain environment variable name: letters, digits, and `_`, not
/// starting with a digit.
fn plain_variable(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The environment variables that point a program of `style` at `gateway`, with `key` and,
/// if given, `model`. A variable may be set to the empty string, which the agent gets set and
/// empty, not unset.
///
/// # Panics
///
/// Panics in debug and test builds if `key` is empty (contract violation): the configuration
/// gives no agent an empty key. In release builds an empty key gives no variables, and the
/// violation is logged.
///
/// # Examples
///
/// ```
/// use guru::core::agent::gateway::{Gateway, GatewayStyle, variables};
///
/// let vars = variables(Gateway::OpenRouter, GatewayStyle::Anthropic, "sk-or-v1-abc", None);
/// assert!(vars.contains(&("ANTHROPIC_BASE_URL".into(), "https://openrouter.ai/api".into())));
/// assert!(vars.contains(&("ANTHROPIC_API_KEY".into(), String::new())));
/// ```
#[must_use]
#[contract(
    requires(!key.is_empty(), "a gateway's key is not empty"),
    ensures(
        ret.iter().all(|(name, _)| plain_variable(name)),
        "every variable has a plain name"
    )
)]
pub fn variables(
    gateway: Gateway,
    style: GatewayStyle,
    key: &str,
    model: Option<&str>,
) -> Vec<(String, String)> {
    if key.is_empty() {
        crate::core::violation::report("gateway::variables", "a gateway's key is not empty");
        return Vec::new();
    }
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    match style {
        GatewayStyle::Anthropic => {
            let mut vars = vec![
                pair("ANTHROPIC_BASE_URL", gateway.anthropic_url()),
                pair("ANTHROPIC_AUTH_TOKEN", key),
                // Set and empty, so that a key of Anthropic's where the agent runs is not
                // sent to the gateway.
                pair("ANTHROPIC_API_KEY", ""),
            ];
            if let Some(model) = model {
                for name in [
                    "ANTHROPIC_DEFAULT_OPUS_MODEL",
                    "ANTHROPIC_DEFAULT_SONNET_MODEL",
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                ] {
                    vars.push(pair(name, model));
                }
            }
            vars
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_anthropic_style_points_at_openrouter_s_anthropic_api() {
        let vars = variables(
            Gateway::OpenRouter,
            GatewayStyle::Anthropic,
            "sk-or-v1-secret",
            Some("~anthropic/claude-sonnet-latest"),
        );
        let get = |name: &str| {
            vars.iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.as_str())
        };
        // Not `/api/v1`: the client adds `/v1/messages`.
        assert_eq!(get("ANTHROPIC_BASE_URL"), Some("https://openrouter.ai/api"));
        assert_eq!(get("ANTHROPIC_AUTH_TOKEN"), Some("sk-or-v1-secret"));
        assert_eq!(get("ANTHROPIC_API_KEY"), Some(""));
        for name in [
            "ANTHROPIC_DEFAULT_OPUS_MODEL",
            "ANTHROPIC_DEFAULT_SONNET_MODEL",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL",
        ] {
            assert_eq!(get(name), Some("~anthropic/claude-sonnet-latest"), "{name}");
        }
    }

    #[test]
    fn without_a_model_the_agent_chooses() {
        let vars = variables(Gateway::OpenRouter, GatewayStyle::Anthropic, "k", None);
        assert_eq!(vars.len(), 3);
        assert!(!vars.iter().any(|(n, _)| n.ends_with("_MODEL")));
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "a gateway's key is not empty")]
    fn an_empty_key_is_a_contract_violation() {
        let _ = variables(Gateway::OpenRouter, GatewayStyle::Anthropic, "", None);
    }

    #[test]
    fn the_debug_output_of_the_keys_hides_them() {
        let gateways = GatewaysConfig::new().with_key(Gateway::OpenRouter, "sk-or-v1-hunter2");
        let shown = format!("{gateways:?}");
        assert!(shown.contains("openrouter"), "{shown}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert_eq!(GatewaysConfig::new().key(Gateway::OpenRouter), None);
        assert_eq!(
            GatewaysConfig::new()
                .with_key(Gateway::OpenRouter, "")
                .key(Gateway::OpenRouter),
            None
        );
    }
}
