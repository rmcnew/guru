//! `[gateways.<name>]` (plan more-agents D11): the keys of the gateways agents' models come
//! through, such as OpenRouter.
//!
//! A key is the user's credential: errors name the key path and the rule, never the value,
//! and a project's configuration cannot set the section (`config/project.rs`).

use std::collections::BTreeMap;

use toml::Spanned;

use super::ConfigError;
use super::presentation::Invalid;
use crate::core::agent::gateway::{Gateway, GatewaysConfig};

/// The fields of `[gateways.<name>]`.
const GATEWAY_FIELDS: &[&str] = &["api_key"];

#[derive(Debug, serde::Deserialize)]
struct GatewaysOnly {
    // A value first, so that a section that is not a table is reported without its contents.
    #[serde(default)]
    gateways: Option<Spanned<toml::Value>>,
}

#[derive(Debug, serde::Deserialize)]
struct GatewayTables {
    #[serde(default)]
    gateways: BTreeMap<String, Spanned<toml::Value>>,
}

/// Where each field of each gateway table is, when every entry of `[gateways]` is a table:
/// an error in a field is reported on the field's line (review more-agents L-3).
#[derive(Debug, serde::Deserialize)]
struct GatewayFields {
    #[serde(default)]
    gateways: BTreeMap<String, BTreeMap<String, Spanned<toml::Value>>>,
}

/// Whether `key` can be an API key: not empty, and without spaces or control characters,
/// which no key holds and which would break the header it is sent in (review more-agents
/// M-4).
fn api_key(key: &str) -> bool {
    !key.is_empty() && !key.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// The names of the gateways, quoted, for messages.
fn gateway_names() -> String {
    let names: Vec<&str> = Gateway::ALL.iter().map(|g| g.name()).collect();
    super::quoted_list(&names)
}

/// Reads `[gateways.<name>]`; a gateway whose table is invalid is reported and has no key.
pub(super) fn parse_gateways(
    text: &str,
    invalid: Invalid<'_>,
    errors: &mut Vec<ConfigError>,
) -> GatewaysConfig {
    let mut gateways = GatewaysConfig::new();
    let section = match toml::from_str::<GatewaysOnly>(text) {
        Ok(GatewaysOnly {
            gateways: Some(section),
        }) => section,
        Ok(GatewaysOnly { gateways: None }) => return gateways,
        Err(e) => {
            let span = e.span().unwrap_or(0..0);
            errors.push(invalid(span, "gateways".into(), e.message().to_string()));
            return gateways;
        }
    };
    if !section.get_ref().is_table() {
        errors.push(invalid(
            section.span(),
            "gateways".into(),
            "must be a table".into(),
        ));
        return gateways;
    }
    // A table: every entry's span is known.
    let Ok(GatewayTables { gateways: tables }) = toml::from_str::<GatewayTables>(text) else {
        return gateways;
    };
    let fields = toml::from_str::<GatewayFields>(text).ok();
    let mut tables: Vec<_> = tables.into_iter().collect();
    tables.sort_by_key(|(_, value)| value.span().start);
    for (name, value) in tables {
        let span = value.span();
        let field_span = |key: &str| {
            fields
                .as_ref()
                .and_then(|f| f.gateways.get(&name))
                .and_then(|table| table.get(key))
                .map_or_else(|| span.clone(), Spanned::span)
        };
        let path = format!("gateways.{name}");
        let Some(gateway) = Gateway::from_name(&name) else {
            let message = format!(
                "unknown gateway `{name}`, expected one of {}",
                gateway_names()
            );
            errors.push(invalid(span, path, message));
            continue;
        };
        let Some(table) = value.get_ref().as_table() else {
            errors.push(invalid(span, path, "must be a table".into()));
            continue;
        };
        if let Some(key) = table.keys().find(|k| !GATEWAY_FIELDS.contains(&k.as_str())) {
            let message = format!(
                "unknown field `{key}`, expected one of {}",
                super::quoted_list(GATEWAY_FIELDS)
            );
            errors.push(invalid(field_span(key), format!("{path}.{key}"), message));
            continue;
        }
        match table.get("api_key") {
            None => {}
            Some(toml::Value::String(key)) if api_key(key) => {
                gateways = gateways.with_key(gateway, key);
            }
            Some(_) => errors.push(invalid(
                field_span("api_key"),
                format!("{path}.api_key"),
                "must be a non-empty string without spaces or control characters".into(),
            )),
        }
    }
    gateways
}

#[cfg(test)]
mod tests {
    use crate::config::parse;
    use crate::core::agent::gateway::Gateway;

    #[test]
    fn the_openrouter_key_is_read() {
        let text = "[gateways.openrouter]\napi_key = \"sk-or-v1-abc\"\n";
        let (config, errors) = parse(text, "config.toml");
        assert_eq!(errors, []);
        assert_eq!(
            config.gateways.key(Gateway::OpenRouter),
            Some("sk-or-v1-abc")
        );
        let agent = config.agents.get("openrouter").expect("the preset");
        assert_eq!(agent.gateway.as_ref().map(|g| g.key_set), Some(true));
        assert!(
            agent
                .environment
                .contains(&("ANTHROPIC_AUTH_TOKEN".into(), "sk-or-v1-abc".into()))
        );
    }

    #[test]
    fn a_bad_key_is_reported_on_its_line_without_its_value() {
        // Review more-agents M-4: a key of spaces counted as set, and one with spaces around
        // it was sent as it was; L-3: errors named the table's line.
        for text in [
            "[gateways.openrouter]\napi_key = \"\"\n",
            "[gateways.openrouter]\napi_key = \"sk-or-v1-se\\ncret\"\n",
            "[gateways.openrouter]\napi_key = 5\n",
            "[gateways.openrouter]\napi_key = \"   \"\n",
            "[gateways.openrouter]\napi_key = \" sk-or-v1-abc \"\n",
            "[gateways.openrouter]\napi_key = \"sk-or-v1 abc\"\n",
            "[gateways.openrouter]\napi_key = \"sk-or-v1-abc\\t\"\n",
        ] {
            let (config, errors) = parse(text, "config.toml");
            assert_eq!(config.gateways.key(Gateway::OpenRouter), None, "{text}");
            let [error] = errors.as_slice() else {
                panic!("one error for {text}: {errors:?}");
            };
            let message = error.to_string();
            assert!(
                message.contains(
                    "gateways.openrouter.api_key: must be a non-empty string without spaces \
                     or control characters"
                ),
                "{message}"
            );
            assert!(message.starts_with("config.toml:2:"), "{message}");
            assert!(!message.contains("sk-or"), "{message}");
            // Without a key, the agent that needs one is not started.
            let agent = config.agents.get("openrouter").expect("the preset");
            assert_eq!(agent.gateway.as_ref().map(|g| g.key_set), Some(false));
        }
    }

    #[test]
    fn a_gateway_that_is_not_a_table_keeps_the_others_errors_on_their_tables() {
        // Where a field's line cannot be known, the table's is given.
        let text = "[gateways]\nelsewhere = 1\n\n[gateways.openrouter]\nkey = \"k\"\n";
        let (_, errors) = parse(text, "config.toml");
        let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(
            messages[1].starts_with("config.toml:4:")
                && messages[1].contains("gateways.openrouter.key: unknown field"),
            "{messages:?}"
        );
    }

    #[test]
    fn unknown_gateways_and_fields_are_reported() {
        let text =
            "[gateways.elsewhere]\napi_key = \"k\"\n\n[gateways.openrouter]\nkey = \"secret\"\n";
        let (_, errors) = parse(text, "config.toml");
        let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(
            messages[0].contains("gateways.elsewhere: unknown gateway `elsewhere`"),
            "{messages:?}"
        );
        assert!(
            messages[1].starts_with("config.toml:5:")
                && messages[1].contains("gateways.openrouter.key: unknown field `key`"),
            "{messages:?}"
        );
        assert!(
            messages.iter().all(|m| !m.contains("secret")),
            "{messages:?}"
        );
        let (_, errors) = parse("gateways = \"sk-or-v1-secret\"\n", "config.toml");
        assert_eq!(errors.len(), 1);
        assert!(!errors[0].to_string().contains("secret"), "{errors:?}");
    }
}
