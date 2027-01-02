//! `[agents.<name>]` (design §16.1, §17.2, plan M8.1): how guru starts each AI agent, and what
//! the agent may do without asking.

use std::collections::BTreeMap;
use std::time::Duration;

use toml::Spanned;

use super::ConfigError;
use super::presentation::{Invalid, is_plain_name};
use crate::core::agent::config::{AgentOverride, ReviewPolicy, check_override};
use crate::core::agent::gateway::Gateway;

/// The fields of `[agents.<name>]`.
const AGENT_FIELDS: &[&str] = &[
    "command",
    "args",
    "environment",
    "review",
    "confirm_commands",
    "allow_writes",
    "message_limit_mib",
    "request_timeout_ms",
    "output_limit_mib",
    "preset",
    "sign_in",
    "gateway",
    "model",
];

/// The largest `message_limit_mib`: 1 GiB.
const MAX_MESSAGE_MIB: i64 = 1024;

/// The largest `output_limit_mib`: 64 MiB.
const MAX_OUTPUT_MIB: i64 = 64;

/// The longest `request_timeout_ms`: ten minutes.
const MAX_TIMEOUT_MS: i64 = 600_000;

#[derive(Debug, serde::Deserialize)]
struct AgentsOnly {
    #[serde(default)]
    agents: BTreeMap<String, Spanned<toml::Value>>,
}

/// Where each field of each agent table is, when every entry of `[agents]` is a table: an
/// error in a field is reported on the field's line (review more-agents L-3).
#[derive(Debug, serde::Deserialize)]
struct AgentFields {
    #[serde(default)]
    agents: BTreeMap<String, BTreeMap<String, Spanned<toml::Value>>>,
}

/// Reads `[agents.<name>]`; an agent whose table is invalid is reported and ignored.
pub(super) fn parse_agents(
    text: &str,
    invalid: Invalid<'_>,
    errors: &mut Vec<ConfigError>,
) -> Vec<AgentOverride> {
    let section = match toml::from_str::<AgentsOnly>(text) {
        Ok(section) => section,
        Err(e) => {
            let span = e.span().unwrap_or(0..0);
            errors.push(invalid(span, "agents".into(), e.message().to_string()));
            return Vec::new();
        }
    };
    let fields = toml::from_str::<AgentFields>(text).ok();
    let mut entries: Vec<_> = section.agents.into_iter().collect();
    entries.sort_by_key(|(_, value)| value.span().start);
    let mut agents = Vec::new();
    for (name, value) in entries {
        let path = format!("agents.{name}");
        if !is_plain_name(&name) {
            let message = "an agent name has only letters, digits, `_`, `-`, and `.`";
            errors.push(invalid(value.span(), path, message.into()));
            continue;
        }
        // What shows only on the agent the table builds: its preset, and whether it takes a
        // gateway and a model (plan more-agents D14).
        let checked =
            agent(&name, value.get_ref()).and_then(|agent| match check_override(&agent) {
                Some((key, message)) => Err((key.to_string(), message)),
                None => Ok(agent),
            });
        match checked {
            Ok(agent) => agents.push(agent),
            Err((key, message)) => {
                let span = fields
                    .as_ref()
                    .and_then(|f| f.agents.get(&name))
                    .and_then(|table| table.get(&key))
                    .map_or_else(|| value.span(), Spanned::span);
                let key = if key.is_empty() {
                    path
                } else {
                    format!("{path}.{key}")
                };
                errors.push(invalid(span, key, message));
            }
        }
    }
    agents
}

type FieldError = (String, String);

/// Whether `name` can name a variable on every system an agent runs on: POSIX shells, which
/// start agents on SSH hosts and in containers, take `[A-Za-z_][A-Za-z0-9_]*` only (review M8
/// L-1).
fn variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn fail(key: &str, message: &str) -> FieldError {
    (key.to_string(), message.to_string())
}

/// An integer field within `range`, if set.
fn integer(
    table: &toml::Table,
    key: &str,
    range: std::ops::RangeInclusive<i64>,
) -> Result<Option<i64>, FieldError> {
    match table.get(key) {
        None => Ok(None),
        Some(value) => match value.as_integer() {
            Some(n) if range.contains(&n) => Ok(Some(n)),
            _ => Err(fail(
                key,
                &format!("must be between {} and {}", range.start(), range.end()),
            )),
        },
    }
}

/// A boolean field, if set.
fn boolean(table: &toml::Table, key: &str) -> Result<Option<bool>, FieldError> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::Boolean(b)) => Ok(Some(*b)),
        Some(_) => Err(fail(key, "must be true or false")),
    }
}

/// Checks one agent table.
fn agent(name: &str, value: &toml::Value) -> Result<AgentOverride, FieldError> {
    let Some(table) = value.as_table() else {
        return Err((String::new(), "must be a table".into()));
    };
    for key in table.keys() {
        if !AGENT_FIELDS.contains(&key.as_str()) {
            return Err((
                key.clone(),
                format!(
                    "unknown field `{key}`, expected one of {}",
                    super::quoted_list(AGENT_FIELDS)
                ),
            ));
        }
    }
    let command = match table.get("command") {
        None => None,
        Some(toml::Value::String(s)) if !s.is_empty() && !s.contains('\0') => Some(s.clone()),
        Some(_) => return Err(fail("command", "must be a non-empty string")),
    };
    let args = match table.get("args") {
        None => None,
        Some(value) => {
            let items: Option<Vec<String>> = value.as_array().and_then(|items| {
                items
                    .iter()
                    .map(|i| i.as_str().filter(|s| !s.contains('\0')).map(str::to_string))
                    .collect()
            });
            Some(items.ok_or_else(|| fail("args", "must be a list of strings"))?)
        }
    };
    let environment = match table.get("environment") {
        None => None,
        Some(toml::Value::Table(vars)) => {
            let mut out = Vec::new();
            for (k, v) in vars {
                match v.as_str() {
                    Some(v) if variable_name(k) && !v.contains('\0') => {
                        out.push((k.clone(), v.to_string()));
                    }
                    Some(_) if !variable_name(k) => {
                        return Err(fail(
                            "environment",
                            &format!(
                                "{k:?} is not a variable name: letters, digits, and `_`, not \
                                 starting with a digit"
                            ),
                        ));
                    }
                    _ => return Err(fail("environment", "must be a table of names and strings")),
                }
            }
            Some(out)
        }
        Some(_) => return Err(fail("environment", "must be a table of names and strings")),
    };
    let review = match table.get("review") {
        None => None,
        Some(toml::Value::String(s)) if s == "always" => Some(ReviewPolicy::Always),
        Some(toml::Value::String(s)) if s == "on-demand" => Some(ReviewPolicy::OnDemand),
        Some(_) => return Err(fail("review", "must be \"always\" or \"on-demand\"")),
    };
    let preset = match table.get("preset") {
        None => None,
        Some(toml::Value::String(s)) if is_plain_name(s) => Some(s.clone()),
        Some(_) => return Err(fail("preset", "must be a preset's name")),
    };
    let sign_in = match table.get("sign_in") {
        None => None,
        Some(value) => {
            let items: Option<Vec<String>> = value.as_array().and_then(|items| {
                items
                    .iter()
                    .map(|i| i.as_str().filter(|s| !s.contains('\0')).map(str::to_string))
                    .collect()
            });
            match items {
                Some(items) if items.first().is_none_or(|program| !program.is_empty()) => {
                    Some(items)
                }
                _ => {
                    return Err(fail(
                        "sign_in",
                        "must be a list of strings whose first, the program, is not empty, or \
                         [] for none",
                    ));
                }
            }
        }
    };
    let gateway = match table.get("gateway") {
        None => None,
        Some(value) => match value.as_str().and_then(Gateway::from_name) {
            Some(gateway) => Some(gateway),
            None => {
                let names: Vec<&str> = Gateway::ALL.iter().map(|g| g.name()).collect();
                return Err(fail(
                    "gateway",
                    &format!(
                        "unknown gateway, expected one of {}",
                        super::quoted_list(&names)
                    ),
                ));
            }
        },
    };
    // A name with spaces around it, or of spaces only, names no model (review more-agents
    // M-4).
    let model = match table.get("model") {
        None => None,
        Some(toml::Value::String(s))
            if !s.trim().is_empty() && s.trim() == s && !s.chars().any(char::is_control) =>
        {
            Some(s.clone())
        }
        Some(_) => {
            return Err(fail(
                "model",
                "must be a model's name, without control characters or spaces around it",
            ));
        }
    };
    let mib = |n: i64| usize::try_from(n).ok().map(|n| n << 20);
    Ok(AgentOverride {
        name: name.to_string(),
        command,
        args,
        environment,
        review,
        confirm_commands: boolean(table, "confirm_commands")?,
        allow_writes: boolean(table, "allow_writes")?,
        message_limit: integer(table, "message_limit_mib", 1..=MAX_MESSAGE_MIB)?.and_then(mib),
        request_timeout: integer(table, "request_timeout_ms", 1..=MAX_TIMEOUT_MS)?
            .and_then(|n| u64::try_from(n).ok())
            .map(Duration::from_millis),
        output_limit: integer(table, "output_limit_mib", 1..=MAX_OUTPUT_MIB)?.and_then(mib),
        preset,
        sign_in,
        gateway,
        model,
    })
}

#[cfg(test)]
mod tests {
    use crate::config::parse;
    use crate::core::agent::config::ReviewPolicy;
    use std::time::Duration;

    #[test]
    fn agent_tables_change_presets_and_add_agents() {
        let text = r#"
[agents.claude]
review = "on-demand"
environment = { ANTHROPIC_API_KEY = "k" }

[agents.mine]
command = "my-agent"
args = ["--acp"]
confirm_commands = false
allow_writes = true
request_timeout_ms = 5000
output_limit_mib = 2
"#;
        let (config, errors) = parse(text, "config.toml");
        assert_eq!(errors, []);
        let claude = config.agents.get("claude").expect("the preset");
        assert_eq!(claude.review, ReviewPolicy::OnDemand);
        assert_eq!(
            claude.environment,
            [("ANTHROPIC_API_KEY".into(), "k".into())]
        );
        let mine = config.agents.get("mine").expect("added");
        assert_eq!(mine.command_line(), "my-agent --acp");
        assert!(!mine.confirm_commands && mine.allow_writes);
        assert_eq!(mine.request_timeout, Duration::from_secs(5));
        assert_eq!(mine.output_limit, 2 << 20);
    }

    #[test]
    fn invalid_agent_tables_are_reported_with_their_keys() {
        let text = r#"
[agents.a]
review = "sometimes"

[agents.b]
colour = "red"

[agents."c d"]
command = "x"

[agents.e]
message_limit_mib = 0

[agents.f]
environment = { "FOO-BAR" = "x" }

[agents.g]
environment = { "1A" = "x" }
"#;
        let (config, errors) = parse(text, "config.toml");
        let shown: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert_eq!(shown.len(), 6, "{shown:?}");
        assert!(shown[0].contains("agents.a.review"), "{shown:?}");
        assert!(shown[1].contains("agents.b.colour"), "{shown:?}");
        assert!(shown[2].contains("an agent name"), "{shown:?}");
        assert!(shown[3].contains("agents.e.message_limit_mib"), "{shown:?}");
        // Review M8 L-1: names a POSIX shell refuses fail when read, not on a remote host.
        assert!(shown[4].contains("agents.f.environment"), "{shown:?}");
        assert!(
            shown[4].contains("\"FOO-BAR\" is not a variable name"),
            "{shown:?}"
        );
        assert!(shown[5].contains("agents.g.environment"), "{shown:?}");
        assert!(config.agents.get("a").is_none());
        assert!(config.agents.get("f").is_none());
    }

    #[test]
    fn the_new_keys_build_agents_from_presets_and_gateways() {
        let text = r#"
[gateways.openrouter]
api_key = "sk-or-v1-secret"

[agents.openrouter]
model = "~anthropic/claude-sonnet-latest"

[agents.claude-or]
preset = "claude"
gateway = "openrouter"

[agents.copilot]
sign_in = []

[agents.codex]
sign_in = ["codex", "login"]
"#;
        let (config, errors) = parse(text, "config.toml");
        assert_eq!(errors, []);
        let openrouter = config.agents.get("openrouter").expect("the preset");
        let used = openrouter.gateway.as_ref().expect("a gateway");
        assert_eq!(
            used.model.as_deref(),
            Some("~anthropic/claude-sonnet-latest")
        );
        assert!(used.key_set);
        let claude_or = config.agents.get("claude-or").expect("added");
        assert_eq!(claude_or.command, "claude-agent-acp");
        assert!(claude_or.gateway.as_ref().is_some_and(|g| g.key_set));
        assert_eq!(
            config.agents.get("copilot").and_then(|a| a.sign_in.clone()),
            None
        );
        assert_eq!(
            config.agents.get("codex").and_then(|a| a.sign_in.clone()),
            Some(vec!["codex".into(), "login".into()])
        );
        assert!(!format!("{:?}", config.agents).contains("sk-or-v1-secret"));
        assert!(!format!("{:?}", config.gateways).contains("sk-or-v1-secret"));
    }

    #[test]
    fn mistakes_in_the_new_keys_are_reported_where_they_are() {
        let text = r#"
[gateways.openrouter]
api_key = "sk-or-v1-secret"

[agents.a]
gateway = "elsewhere"

[agents.b]
gateway = "openrouter"
preset = "codex"

[agents.c]
model = "m"
preset = "claude"

[agents.d]
preset = "openrouter"
model = "bad\u0007model"

[agents.e]
sign_in = ["", "login"]

[agents.f]
preset = "mine"

[agents.mine]
command = "mine"

[agents.g]
sign_in = "codex login"
"#;
        let (config, errors) = parse(text, "config.toml");
        let shown: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert_eq!(shown.len(), 7, "{shown:?}");
        // Each on the line of its key (review more-agents L-3).
        let expect = [
            ("config.toml:6:", "agents.a.gateway: unknown gateway"),
            (
                "config.toml:9:",
                "agents.b.gateway: guru does not know how to point",
            ),
            ("config.toml:13:", "agents.c.model: is a gateway's model"),
            ("config.toml:18:", "agents.d.model: must be a model's name"),
            (
                "config.toml:21:",
                "agents.e.sign_in: must be a list of strings",
            ),
            // A preset names a preset, never another agent.
            ("config.toml:24:", "agents.f.preset: unknown preset `mine`"),
            ("config.toml:30:", "agents.g.sign_in"),
        ];
        for (message, (place, text)) in shown.iter().zip(expect) {
            assert!(message.starts_with(place), "{message}");
            assert!(message.contains(text), "{message}");
            assert!(!message.contains("sk-or"), "{message}");
        }
        for name in ["a", "b", "c", "d", "e", "f", "g"] {
            assert!(config.agents.get(name).is_none(), "{name}");
        }
        assert!(config.agents.get("mine").is_some());
    }

    #[test]
    fn a_model_of_spaces_or_with_spaces_around_it_is_refused() {
        // Review more-agents M-4.
        for model in ["   ", " ~anthropic/claude-sonnet-latest", "m\t"] {
            let text = format!("[agents.openrouter]\nmodel = {model:?}\n");
            let (config, errors) = parse(&text, "config.toml");
            let [error] = errors.as_slice() else {
                panic!("one error for {model:?}: {errors:?}");
            };
            let message = error.to_string();
            assert!(
                message.starts_with("config.toml:2:")
                    && message.contains("agents.openrouter.model: must be a model's name"),
                "{message}"
            );
            // The preset stays as it was.
            let agent = config.agents.get("openrouter").expect("the preset");
            assert_eq!(agent.gateway.as_ref().and_then(|g| g.model.clone()), None);
        }
        let text = "[agents.openrouter]\nmodel = \"vendor/a model\"\n";
        let (_, errors) = parse(text, "config.toml");
        assert_eq!(
            errors,
            [],
            "a space inside a name is the provider's to judge"
        );
    }

    #[test]
    fn agent_keys_cannot_choose_where_an_agent_runs() {
        // Plan agent-protection §4.6: agents never run locally, and no key says otherwise.
        let text = r#"
[agents]
local = true

[agents.claude]
run_locally = true
"#;
        let (config, errors) = parse(text, "config.toml");
        let shown: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(shown[0].contains("agents.local"), "{shown:?}");
        assert!(shown[1].contains("agents.claude.run_locally"), "{shown:?}");
        assert!(config.agents.get("local").is_none());
    }
}
