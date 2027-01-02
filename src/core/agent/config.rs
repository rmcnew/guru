//! The configuration of AI agents (design §16.1, §17.2, plan M8.1): the built-in presets and
//! `[agents.<name>]` tables.
//!
//! Presets only name commands; guru installs nothing. An agent runs in the environment of the
//! project it works on (design D24), which is a container or an SSH host and never the local
//! machine (`core::agent::placement`), so its program, and its credentials, must be there
//! (design Q2): nothing from guru's own environment is passed on to it but the variables its
//! `environment` table names, and those that point it at a gateway ([`super::gateway`]). No
//! key chooses where an agent runs.
//!
//! There is no default agent (plan more-agents D1): the user names or picks one.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use contracts::*;

use super::gateway::{self, Gateway, GatewayStyle, GatewayUse, GatewaysConfig};

/// The default limit on one message from an agent: 64 MiB (design G28).
pub const DEFAULT_MESSAGE_LIMIT: usize = 64 << 20;

/// How long a request to an agent may wait for its answer, by default. A prompt is not
/// limited: a turn takes as long as the agent works, and `:Agent cancel` ends it.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// How much of a command's output an agent's terminal keeps, by default: 1 MiB (design
/// §16.3). An agent may ask for less.
pub const DEFAULT_OUTPUT_LIMIT: usize = 1 << 20;

/// How much of an agent's standard error `:Agent log` keeps: 256 KiB (design G28).
pub const LOG_LIMIT: usize = 256 * 1024;

/// When guru asks the user to review the files an agent wrote in a turn (design §16.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReviewPolicy {
    /// When the turn ends (`review = "always"`).
    #[default]
    Always,
    /// Only when the user asks, with `gr` or `:Agent review` (`review = "on-demand"`).
    OnDemand,
}

impl fmt::Display for ReviewPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ReviewPolicy::Always => "always",
            ReviewPolicy::OnDemand => "on-demand",
        })
    }
}

/// One agent: how to start it, and what it may do without asking.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentConfig {
    /// Its name, the key of `[agents.<name>]`.
    pub name: String,
    /// The program.
    pub command: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Environment variables for it (design Q2).
    pub environment: Vec<(String, String)>,
    /// When the files it writes are reviewed.
    pub review: ReviewPolicy,
    /// Whether each command it runs needs the user's confirmation, unless allowed for the
    /// session.
    pub confirm_commands: bool,
    /// Whether its writes inside the project are accepted for the whole session without
    /// asking (design §16.5). Writes outside the project, and to `.git/`, `.guru/`, and
    /// `.devcontainer/`, are always confirmed (design G20).
    pub allow_writes: bool,
    /// The longest message guru reads from it, in bytes (design G28).
    pub message_limit: usize,
    /// How long a request other than a prompt may wait for its answer.
    pub request_timeout: Duration,
    /// The most output of a command it runs that guru keeps, in bytes.
    pub output_limit: usize,
    /// How to install it, for the message when its program is missing.
    pub install_hint: Option<String>,
    /// The program and arguments that sign the user in to it, which `:Agent login` runs in
    /// the terminal where the agent runs (plan more-agents D7).
    pub sign_in: Option<Vec<String>>,
    /// The gateway its models come through, if any; it holds no key.
    pub gateway: Option<GatewayUse>,
    /// How its program is pointed at a gateway, if guru knows. Only presets set it.
    pub gateway_style: Option<GatewayStyle>,
}

impl fmt::Debug for AgentConfig {
    // The environment's values may be credentials (design §21): only their names are shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.environment.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("AgentConfig")
            .field("name", &self.name)
            .field("command", &self.command)
            .field("args", &self.args)
            .field("environment", &names)
            .field("review", &self.review)
            .field("confirm_commands", &self.confirm_commands)
            .field("allow_writes", &self.allow_writes)
            .field("message_limit", &self.message_limit)
            .field("request_timeout", &self.request_timeout)
            .field("output_limit", &self.output_limit)
            .field("sign_in", &self.sign_in)
            .field("gateway", &self.gateway)
            .field("gateway_style", &self.gateway_style)
            .finish_non_exhaustive()
    }
}

impl AgentConfig {
    /// An agent with defaults for everything but its name, command, and arguments.
    ///
    /// # Examples
    ///
    /// ```
    /// use guru::core::agent::config::AgentConfig;
    ///
    /// let agent = AgentConfig::new("mine", "my-agent", &["--acp"]);
    /// assert_eq!(agent.command_line(), "my-agent --acp");
    /// assert!(agent.confirm_commands);
    /// ```
    #[must_use]
    pub fn new(name: &str, command: &str, args: &[&str]) -> Self {
        Self {
            name: name.to_string(),
            command: command.to_string(),
            args: args.iter().map(|a| (*a).to_string()).collect(),
            environment: Vec::new(),
            review: ReviewPolicy::default(),
            confirm_commands: true,
            allow_writes: false,
            message_limit: DEFAULT_MESSAGE_LIMIT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            output_limit: DEFAULT_OUTPUT_LIMIT,
            install_hint: None,
            sign_in: None,
            gateway: None,
            gateway_style: None,
        }
    }

    fn with_hint(mut self, hint: &str) -> Self {
        self.install_hint = Some(hint.to_string());
        self
    }

    fn with_sign_in(mut self, command: &[&str]) -> Self {
        self.sign_in = Some(command.iter().map(|w| (*w).to_string()).collect());
        self
    }

    fn with_variable(mut self, name: &str, value: &str) -> Self {
        self.environment.push((name.to_string(), value.to_string()));
        self
    }

    fn with_style(mut self, style: GatewayStyle) -> Self {
        self.gateway_style = Some(style);
        self
    }

    fn with_gateway(mut self, gateway: Gateway) -> Self {
        self.gateway = Some(GatewayUse {
            gateway,
            model: None,
            key_set: false,
        });
        self
    }

    /// The command line, as messages show it.
    #[must_use]
    pub fn command_line(&self) -> String {
        std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// An `[agents.<name>]` table: each field it sets replaces the preset's (or, for an agent
/// that has no preset, the default).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct AgentOverride {
    /// The agent's name.
    pub name: String,
    /// `command`.
    pub command: Option<String>,
    /// `args`.
    pub args: Option<Vec<String>>,
    /// `environment`.
    pub environment: Option<Vec<(String, String)>>,
    /// `review`.
    pub review: Option<ReviewPolicy>,
    /// `confirm_commands`.
    pub confirm_commands: Option<bool>,
    /// `allow_writes`.
    pub allow_writes: Option<bool>,
    /// `message_limit_mib`, in bytes.
    pub message_limit: Option<usize>,
    /// `request_timeout_ms`.
    pub request_timeout: Option<Duration>,
    /// `output_limit_mib`, in bytes.
    pub output_limit: Option<usize>,
    /// `preset`: the preset the agent starts from, under its own name (plan more-agents D13);
    /// without it, the preset of the agent's name, if there is one.
    pub preset: Option<String>,
    /// `sign_in`; an empty list removes the preset's (plan more-agents D26).
    pub sign_in: Option<Vec<String>>,
    /// `gateway`.
    pub gateway: Option<Gateway>,
    /// `model`: the model the agent asks its gateway for.
    pub model: Option<String>,
}

impl fmt::Debug for AgentOverride {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Option<Vec<&str>> = self
            .environment
            .as_ref()
            .map(|vars| vars.iter().map(|(k, _)| k.as_str()).collect());
        f.debug_struct("AgentOverride")
            .field("name", &self.name)
            .field("command", &self.command)
            .field("args", &self.args)
            .field("environment", &names)
            .field("review", &self.review)
            .field("confirm_commands", &self.confirm_commands)
            .field("allow_writes", &self.allow_writes)
            .field("preset", &self.preset)
            .field("sign_in", &self.sign_in)
            .field("gateway", &self.gateway)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

/// How to install the Claude adapter, which the `claude` and `openrouter` presets run.
const CLAUDE_HINT: &str = "install it in the devcontainer or on the SSH host with `npm install \
                           -g @agentclientprotocol/claude-agent-acp` (Node.js 22 or newer)";

/// The built-in presets (design §16.1, plan more-agents D4), in alphabetical order. They
/// name installed programs, never a download (D3), and pass nothing that lets an agent act
/// without asking (D5).
fn presets() -> Vec<AgentConfig> {
    vec![
        AgentConfig::new("antigravity", "agy", &["acp"]).with_hint(
            "install the Antigravity CLI (`agy`) in the devcontainer or on the SSH host, and \
             sign in with it once",
        ),
        AgentConfig::new("claude", "claude-agent-acp", &[])
            .with_hint(CLAUDE_HINT)
            .with_style(GatewayStyle::Anthropic),
        // A browser sign-in cannot finish where the agent runs: `NO_BROWSER` hides it, and
        // `codex login --device-auth` signs in with a code instead (D8).
        AgentConfig::new("codex", "codex-acp", &[])
            .with_hint(
                "install it in the devcontainer or on the SSH host with `npm install -g \
                 @agentclientprotocol/codex-acp`, and `@openai/codex` for `codex login`",
            )
            .with_variable("NO_BROWSER", "1")
            .with_sign_in(&["codex", "login", "--device-auth"]),
        AgentConfig::new("copilot", "copilot", &["--acp", "--stdio"])
            .with_hint(
                "install GitHub Copilot CLI in the devcontainer or on the SSH host with `npm \
                 install -g @github/copilot` (Node.js 22 or newer), or GitHub's install script",
            )
            .with_sign_in(&["copilot", "login", "--device-code"]),
        // Kimi Code CLI signs in through the terminal method its ACP server offers (D10).
        AgentConfig::new("kimi", "kimi", &["acp"]).with_hint(
            "install Kimi Code CLI in the devcontainer or on the SSH host with `npm install -g \
             @moonshot-ai/kimi-code` (Node.js 24.15 or newer), or Moonshot AI's install script; \
             not the Python `kimi-cli`",
        ),
        // The Claude adapter through OpenRouter (D12).
        AgentConfig::new("openrouter", "claude-agent-acp", &[])
            .with_hint(CLAUDE_HINT)
            .with_style(GatewayStyle::Anthropic)
            .with_gateway(Gateway::OpenRouter),
    ]
}

/// The name of every preset, in order.
#[must_use]
pub fn preset_names() -> Vec<String> {
    presets().into_iter().map(|p| p.name).collect()
}

/// The file name of a command: the part after its last `/`.
fn file_name(command: &str) -> &str {
    command.rsplit('/').next().unwrap_or(command)
}

/// The agent an `[agents.<name>]` table starts from: the preset it names, or the preset of
/// its name, with the table's `command` applied. A command of another program (another file
/// name) loses the preset's install hint, `sign_in`, gateway style, and with the style the
/// preset's gateway (plan more-agents D23).
fn base(over: &AgentOverride, presets: &[AgentConfig]) -> AgentConfig {
    let from = over.preset.as_deref().unwrap_or(&over.name);
    let mut agent = match presets.iter().find(|p| p.name == from) {
        Some(preset) => {
            let mut agent = preset.clone();
            agent.name.clone_from(&over.name);
            agent
        }
        None => {
            let command = over.command.as_deref().unwrap_or(&over.name);
            AgentConfig::new(&over.name, command, &[])
        }
    };
    if let Some(command) = &over.command {
        if file_name(command) != file_name(&agent.command) {
            agent.install_hint = None;
            agent.sign_in = None;
            agent.gateway_style = None;
            agent.gateway = None;
        }
        agent.command.clone_from(command);
    }
    agent
}

/// What is wrong with `over` that shows only on the agent it builds, if anything: the key,
/// and the message. `config/agents.rs` reports it where the table is.
pub(crate) fn check_override(over: &AgentOverride) -> Option<(&'static str, String)> {
    let presets = presets();
    if let Some(preset) = &over.preset
        && !presets.iter().any(|p| p.name == *preset)
    {
        let names: Vec<String> = presets.iter().map(|p| format!("`{}`", p.name)).collect();
        return Some((
            "preset",
            format!(
                "unknown preset `{preset}`, expected one of {}",
                names.join(", ")
            ),
        ));
    }
    let agent = base(over, &presets);
    if over.gateway.is_some() && agent.gateway_style.is_none() {
        return Some((
            "gateway",
            "guru does not know how to point this agent's program at a gateway; set the \
             gateway up in the agent's own configuration where it runs"
                .to_string(),
        ));
    }
    if over.model.is_some() && over.gateway.is_none() && agent.gateway.is_none() {
        return Some((
            "model",
            "is a gateway's model: set `gateway`, or start from a preset that has one".to_string(),
        ));
    }
    None
}

/// Every agent guru knows: the presets, changed and added to by `[agents.<name>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentsConfig {
    agents: Vec<Arc<AgentConfig>>,
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self::new(&[], &GatewaysConfig::new())
    }
}

/// Whether every agent of `agents` whose gateway has a key holds the gateway's variables in
/// its environment, but for those its table sets itself.
fn holds_gateway_variables(
    agents: &AgentsConfig,
    overrides: &[AgentOverride],
    gateways: &GatewaysConfig,
) -> bool {
    agents.agents.iter().all(|agent| {
        let (Some(used), Some(style)) = (&agent.gateway, agent.gateway_style) else {
            return true;
        };
        let Some(key) = gateways.key(used.gateway) else {
            return true;
        };
        let own: Vec<&str> = overrides
            .iter()
            .filter(|o| o.name == agent.name)
            .filter_map(|o| o.environment.as_ref())
            .flatten()
            .map(|(name, _)| name.as_str())
            .collect();
        gateway::variables(used.gateway, style, key, used.model.as_deref())
            .iter()
            .all(|pair| own.contains(&pair.0.as_str()) || agent.environment.contains(pair))
    })
}

/// Sets `name` to `value` in `environment`, in place of an earlier value.
fn set_variable(environment: &mut Vec<(String, String)>, name: &str, value: &str) {
    match environment.iter_mut().find(|(n, _)| n == name) {
        Some(pair) => value.clone_into(&mut pair.1),
        None => environment.push((name.to_string(), value.to_string())),
    }
}

impl AgentsConfig {
    /// The presets with `overrides` applied, in order: presets first, then agents that only
    /// the configuration names. An agent's environment is merged key by key (plan
    /// more-agents D6): its preset's, then its gateway's variables, with the key from
    /// `gateways`, then its table's, a later value replacing an earlier one.
    ///
    /// # Examples
    ///
    /// ```
    /// use guru::core::agent::config::{AgentOverride, AgentsConfig};
    /// use guru::core::agent::gateway::GatewaysConfig;
    ///
    /// let mine = AgentOverride {
    ///     name: "mine".into(),
    ///     command: Some("my-agent".into()),
    ///     ..AgentOverride::default()
    /// };
    /// let agents = AgentsConfig::new(&[mine], &GatewaysConfig::new());
    /// assert_eq!(agents.names().last(), Some(&"mine"));
    /// assert_eq!(agents.get("claude").map(|a| a.command.as_str()), Some("claude-agent-acp"));
    /// ```
    #[must_use]
    #[ensures(
        overrides.iter().all(|o| ret.get(&o.name).is_some()),
        "every agent the configuration names is there"
    )]
    #[ensures(
        holds_gateway_variables(&ret, overrides, gateways),
        "an agent whose gateway has a key holds the gateway's variables"
    )]
    pub fn new(overrides: &[AgentOverride], gateways: &GatewaysConfig) -> Self {
        let presets = presets();
        let mut agents: Vec<(AgentConfig, Option<&AgentOverride>)> =
            presets.iter().cloned().map(|p| (p, None)).collect();
        for over in overrides {
            let agent = base(over, &presets);
            match agents.iter_mut().find(|(a, _)| a.name == over.name) {
                Some(slot) => *slot = (agent, Some(over)),
                None => agents.push((agent, Some(over))),
            }
        }
        let agents = agents
            .into_iter()
            .map(|(agent, over)| Arc::new(Self::build(agent, over, gateways)))
            .collect();
        Self { agents }
    }

    /// Applies `over`'s fields to `agent`, the agent it starts from (see [`base`]), and
    /// merges its environment.
    fn build(
        mut agent: AgentConfig,
        over: Option<&AgentOverride>,
        gateways: &GatewaysConfig,
    ) -> AgentConfig {
        if let Some(over) = over {
            if let Some(args) = &over.args {
                agent.args.clone_from(args);
            }
            if let Some(review) = over.review {
                agent.review = review;
            }
            if let Some(confirm) = over.confirm_commands {
                agent.confirm_commands = confirm;
            }
            if let Some(allow) = over.allow_writes {
                agent.allow_writes = allow;
            }
            if let Some(limit) = over.message_limit {
                agent.message_limit = limit;
            }
            if let Some(timeout) = over.request_timeout {
                agent.request_timeout = timeout;
            }
            if let Some(limit) = over.output_limit {
                agent.output_limit = limit;
            }
            if let Some(sign_in) = &over.sign_in {
                agent.sign_in = (!sign_in.is_empty()).then(|| sign_in.clone());
            }
            // A gateway only for a program guru knows how to point at one (D14); the
            // configuration reports the others.
            if let Some(gateway) = over.gateway
                && agent.gateway_style.is_some()
            {
                agent.gateway = Some(GatewayUse {
                    gateway,
                    model: None,
                    key_set: false,
                });
            }
            if let (Some(model), Some(used)) = (&over.model, agent.gateway.as_mut()) {
                used.model = Some(model.clone());
            }
        }
        if let Some(used) = agent.gateway.as_mut() {
            let key = gateways.key(used.gateway);
            used.key_set = key.is_some();
            if let (Some(key), Some(style)) = (key, agent.gateway_style) {
                for (name, value) in
                    gateway::variables(used.gateway, style, key, used.model.as_deref())
                {
                    set_variable(&mut agent.environment, &name, &value);
                }
            }
        }
        if let Some(environment) = over.and_then(|o| o.environment.as_ref()) {
            for (name, value) in environment {
                set_variable(&mut agent.environment, name, value);
            }
        }
        agent
    }

    /// The agent named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Arc<AgentConfig>> {
        self.agents.iter().find(|a| a.name == name)
    }

    /// The names of every agent, presets first.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.agents.iter().map(|a| a.name.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_change_presets_and_add_agents() {
        let claude = AgentOverride {
            name: "claude".into(),
            args: Some(vec!["--verbose".into()]),
            review: Some(ReviewPolicy::OnDemand),
            environment: Some(vec![("ANTHROPIC_API_KEY".into(), "secret".into())]),
            ..AgentOverride::default()
        };
        let other = AgentOverride {
            name: "other".into(),
            ..AgentOverride::default()
        };
        let agents = AgentsConfig::new(&[claude, other], &GatewaysConfig::new());
        let claude = agents.get("claude").expect("the preset");
        assert_eq!(claude.command_line(), "claude-agent-acp --verbose");
        assert_eq!(claude.review, ReviewPolicy::OnDemand);
        assert!(claude.install_hint.is_some());
        // An agent without a command runs the program of its name.
        assert_eq!(
            agents.get("other").map(|a| a.command.as_str()),
            Some("other")
        );
        assert_eq!(
            agents.names(),
            [
                "antigravity",
                "claude",
                "codex",
                "copilot",
                "kimi",
                "openrouter",
                "other"
            ]
        );
    }

    fn build(overrides: &[AgentOverride]) -> AgentsConfig {
        AgentsConfig::new(overrides, &GatewaysConfig::new())
    }

    fn keyed() -> GatewaysConfig {
        GatewaysConfig::new().with_key(Gateway::OpenRouter, "sk-or-v1-secret")
    }

    fn var<'a>(agent: &'a AgentConfig, name: &str) -> Option<&'a str> {
        agent
            .environment
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn another_program_drops_the_presets_hint_sign_in_and_gateway() {
        let agents = build(&[
            AgentOverride {
                name: "claude".into(),
                command: Some("/opt/claude/acp".into()),
                ..AgentOverride::default()
            },
            AgentOverride {
                name: "codex".into(),
                command: Some("my-codex".into()),
                ..AgentOverride::default()
            },
            AgentOverride {
                name: "openrouter".into(),
                command: Some("other".into()),
                ..AgentOverride::default()
            },
        ]);
        let claude = agents.get("claude").expect("claude");
        assert_eq!(claude.install_hint, None);
        assert_eq!(claude.gateway_style, None);
        let codex = agents.get("codex").expect("codex");
        assert_eq!(codex.install_hint, None);
        assert_eq!(codex.sign_in, None);
        // The preset's variables stay: only what is about its own program goes.
        assert_eq!(var(codex, "NO_BROWSER"), Some("1"));
        let openrouter = agents.get("openrouter").expect("openrouter");
        assert_eq!(
            (&openrouter.gateway, openrouter.gateway_style),
            (&None, None)
        );
    }

    #[test]
    fn the_presets_program_under_a_full_path_keeps_its_hint_sign_in_and_style() {
        // Plan more-agents D23.
        let agents = build(&[
            AgentOverride {
                name: "claude".into(),
                command: Some("/usr/local/bin/claude-agent-acp".into()),
                ..AgentOverride::default()
            },
            AgentOverride {
                name: "codex".into(),
                command: Some("/opt/codex/codex-acp".into()),
                ..AgentOverride::default()
            },
        ]);
        let claude = agents.get("claude").expect("claude");
        assert!(claude.install_hint.is_some());
        assert_eq!(claude.gateway_style, Some(GatewayStyle::Anthropic));
        assert_eq!(claude.command, "/usr/local/bin/claude-agent-acp");
        let codex = agents.get("codex").expect("codex");
        assert!(codex.install_hint.is_some());
        assert_eq!(
            codex.sign_in.as_deref(),
            Some(&["codex".to_string(), "login".into(), "--device-auth".into()][..])
        );
    }

    #[test]
    fn another_program_keeps_a_sign_in_its_table_sets() {
        let agents = build(&[AgentOverride {
            name: "codex".into(),
            command: Some("my-codex".into()),
            sign_in: Some(vec!["my-codex".into(), "login".into()]),
            ..AgentOverride::default()
        }]);
        assert_eq!(
            agents.get("codex").and_then(|a| a.sign_in.clone()),
            Some(vec!["my-codex".into(), "login".into()])
        );
    }

    #[test]
    fn the_environment_is_merged_key_by_key() {
        // Plan more-agents D6: the preset's variable stays under the user's table, a user's
        // value replaces it, and an empty value stays set and empty.
        let agents = build(&[
            AgentOverride {
                name: "codex".into(),
                environment: Some(vec![("OPENAI_API_KEY".into(), "k".into())]),
                ..AgentOverride::default()
            },
            AgentOverride {
                name: "codex2".into(),
                preset: Some("codex".into()),
                environment: Some(vec![
                    ("NO_BROWSER".into(), String::new()),
                    ("EMPTY".into(), String::new()),
                ]),
                ..AgentOverride::default()
            },
        ]);
        let codex = agents.get("codex").expect("codex");
        assert_eq!(var(codex, "NO_BROWSER"), Some("1"));
        assert_eq!(var(codex, "OPENAI_API_KEY"), Some("k"));
        let codex2 = agents.get("codex2").expect("codex2");
        assert_eq!(var(codex2, "NO_BROWSER"), Some(""));
        assert_eq!(var(codex2, "EMPTY"), Some(""));
        assert_eq!(codex2.environment.len(), 2);
    }

    #[test]
    fn an_agent_starts_from_a_preset_under_its_own_name() {
        // Plan more-agents D13.
        let agents = build(&[AgentOverride {
            name: "copilot-or".into(),
            preset: Some("copilot".into()),
            ..AgentOverride::default()
        }]);
        let agent = agents.get("copilot-or").expect("added");
        assert_eq!(agent.command_line(), "copilot --acp --stdio");
        assert!(agent.install_hint.is_some());
        assert!(agent.sign_in.is_some());
        // The preset itself is still there.
        assert!(agents.get("copilot").is_some());
        assert_eq!(agents.names().last(), Some(&"copilot-or"));
    }

    #[test]
    fn an_empty_sign_in_removes_the_presets() {
        // Plan more-agents D26.
        let agents = build(&[AgentOverride {
            name: "copilot".into(),
            sign_in: Some(Vec::new()),
            ..AgentOverride::default()
        }]);
        assert_eq!(agents.get("copilot").and_then(|a| a.sign_in.clone()), None);
    }

    #[test]
    fn the_presets_are_alphabetical_and_name_installed_programs() {
        let agents = build(&[]);
        assert_eq!(
            agents.names(),
            [
                "antigravity",
                "claude",
                "codex",
                "copilot",
                "kimi",
                "openrouter"
            ]
        );
        let line = |name: &str| agents.get(name).map(|a| a.command_line());
        assert_eq!(line("antigravity").as_deref(), Some("agy acp"));
        assert_eq!(line("claude").as_deref(), Some("claude-agent-acp"));
        assert_eq!(line("codex").as_deref(), Some("codex-acp"));
        assert_eq!(line("copilot").as_deref(), Some("copilot --acp --stdio"));
        assert_eq!(line("kimi").as_deref(), Some("kimi acp"));
        assert_eq!(line("openrouter").as_deref(), Some("claude-agent-acp"));
        let codex = agents.get("codex").expect("codex");
        assert_eq!(codex.environment, [("NO_BROWSER".into(), "1".into())]);
        let copilot = agents.get("copilot").expect("copilot");
        assert_eq!(
            copilot.sign_in,
            Some(vec![
                "copilot".into(),
                "login".into(),
                "--device-code".into()
            ])
        );
        for agent in agents.names() {
            let agent = agents.get(agent).expect("an agent");
            assert!(agent.install_hint.is_some(), "{}", agent.name);
            // D3 and D5: no downloads, and nothing that lets an agent act without asking.
            let line = format!("{} {:?}", agent.command_line(), agent.environment);
            for word in ["npx", "curl", "allow-all", "yolo", "full-access"] {
                assert!(!line.contains(word), "{line}");
            }
        }
        assert_eq!(preset_names(), agents.names());
    }

    #[test]
    fn the_openrouter_preset_gets_the_gateways_variables_with_a_key() {
        let agents = AgentsConfig::new(
            &[AgentOverride {
                name: "openrouter".into(),
                model: Some("~anthropic/claude-sonnet-latest".into()),
                ..AgentOverride::default()
            }],
            &keyed(),
        );
        let agent = agents.get("openrouter").expect("the preset");
        let used = agent.gateway.as_ref().expect("a gateway");
        assert_eq!(used.gateway, Gateway::OpenRouter);
        assert!(used.key_set);
        assert_eq!(
            used.model.as_deref(),
            Some("~anthropic/claude-sonnet-latest")
        );
        assert_eq!(var(agent, "ANTHROPIC_AUTH_TOKEN"), Some("sk-or-v1-secret"));
        assert_eq!(var(agent, "ANTHROPIC_API_KEY"), Some(""));
        assert_eq!(
            var(agent, "ANTHROPIC_DEFAULT_SONNET_MODEL"),
            Some("~anthropic/claude-sonnet-latest")
        );
        // The key is never shown.
        assert!(!format!("{agents:?}").contains("sk-or-v1-secret"));
        // Without a key, nothing is set, and the agent says so.
        let agents = build(&[]);
        let agent = agents.get("openrouter").expect("the preset");
        assert_eq!(agent.gateway.as_ref().map(|g| g.key_set), Some(false));
        assert!(agent.environment.is_empty());
    }

    #[test]
    fn a_tables_variables_win_over_the_gateways() {
        let agents = AgentsConfig::new(
            &[AgentOverride {
                name: "claude-or".into(),
                preset: Some("claude".into()),
                gateway: Some(Gateway::OpenRouter),
                environment: Some(vec![("ANTHROPIC_BASE_URL".into(), "https://x".into())]),
                ..AgentOverride::default()
            }],
            &keyed(),
        );
        let agent = agents.get("claude-or").expect("added");
        assert_eq!(var(agent, "ANTHROPIC_BASE_URL"), Some("https://x"));
        assert_eq!(var(agent, "ANTHROPIC_AUTH_TOKEN"), Some("sk-or-v1-secret"));
        // The preset `claude` itself has no gateway.
        assert_eq!(agents.get("claude").and_then(|a| a.gateway.clone()), None);
    }

    #[test]
    fn overrides_are_checked_on_the_agent_they_build() {
        let check = |over: AgentOverride| check_override(&over).map(|(key, _)| key);
        let named = |name: &str| AgentOverride {
            name: name.into(),
            ..AgentOverride::default()
        };
        assert_eq!(check(named("claude")), None);
        assert_eq!(
            check(AgentOverride {
                preset: Some("nobody".into()),
                ..named("x")
            }),
            Some("preset")
        );
        assert_eq!(
            check(AgentOverride {
                gateway: Some(Gateway::OpenRouter),
                ..named("codex")
            }),
            Some("gateway")
        );
        assert_eq!(
            check(AgentOverride {
                model: Some("m".into()),
                ..named("claude")
            }),
            Some("model")
        );
        // `model` alone on the preset that has a gateway.
        assert_eq!(
            check(AgentOverride {
                model: Some("m".into()),
                ..named("openrouter")
            }),
            None
        );
        assert_eq!(
            check(AgentOverride {
                preset: Some("openrouter".into()),
                model: Some("m".into()),
                ..named("or2")
            }),
            None
        );
        // Another program loses the preset's gateway.
        assert_eq!(
            check(AgentOverride {
                command: Some("other".into()),
                model: Some("m".into()),
                ..named("openrouter")
            }),
            Some("model")
        );
        assert_eq!(
            check(AgentOverride {
                command: Some("/bin/claude-agent-acp".into()),
                gateway: Some(Gateway::OpenRouter),
                ..named("claude")
            }),
            None
        );
    }

    #[test]
    fn debug_output_hides_environment_values() {
        let mut agent = AgentConfig::new("a", "a", &[]);
        agent.environment.push(("TOKEN".into(), "hunter2".into()));
        let shown = format!("{agent:?}");
        assert!(shown.contains("TOKEN"));
        assert!(!shown.contains("hunter2"));
        let over = AgentOverride {
            environment: Some(vec![("TOKEN".into(), "hunter2".into())]),
            ..AgentOverride::default()
        };
        assert!(!format!("{over:?}").contains("hunter2"));
    }
}
