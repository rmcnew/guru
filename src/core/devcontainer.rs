//! Devcontainer configurations: the pure side of devcontainer detection
//! (`plans/feature-devcontainer-detection_2026-12-26.md`).
//!
//! The file service finds the configurations of the project guru starts in, and reads each
//! one's `name` with [`parse_config_name`]. The editor then offers to start the devcontainer,
//! and once the Dev Containers CLI has started it, opens the project inside it at the location
//! [`workspace_in_container`] gives. Nothing here reads a file: discovery hands over canonical
//! paths, and this module only checks and combines them.

use std::fmt;
use std::ops::Range;

use contracts::*;
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use unicode_segmentation::UnicodeSegmentation;

use crate::core::location::EnvPath;
use crate::core::trust::covers;
use crate::core::violation;

/// The most grapheme clusters of a configuration's name that guru keeps.
pub const NAME_LIMIT: usize = 60;

/// Why a `devcontainer.json` could not be read. Lines and columns count from 1; columns count
/// bytes, as `serde_json` does, and leave out a byte-order mark, as guru's buffer does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum DevcontainerParseError {
    /// A block comment has no `*/`.
    #[error("a comment that starts at line {line}, column {column} has no end")]
    UnclosedComment {
        /// The line of the comment's `/*`.
        line: usize,
        /// The column of the comment's `/*`.
        column: usize,
    },
    /// The text is not JSON once its comments and trailing commas are left out.
    #[error("invalid JSON at line {line}, column {column}")]
    Syntax {
        /// The line where the JSON parser stopped.
        line: usize,
        /// The column where the JSON parser stopped.
        column: usize,
    },
    /// The JSON is valid but is not an object.
    #[error("the configuration is not a JSON object")]
    NotAnObject,
}

/// Reads the `name` of a `devcontainer.json`, the one key guru shows: in the question that
/// offers to start the devcontainer, and in the list of configurations.
///
/// The file is JSON with comments (JSONC), as the Dev Container specification allows: `//`
/// and `/* */` comments, and a comma after the last element of an array or object. A leading
/// byte-order mark is left out, as guru leaves it out when it loads a file, so that an error's
/// column is the one guru shows.
///
/// The name is `None` when it is missing, not a string, or blank. Whitespace around it is left
/// out, and it is cut at [`NAME_LIMIT`] grapheme clusters. Control characters are kept: the UI
/// shows them visibly. When the file names `name` more than once, the last one counts, as in
/// JavaScript. Every other value, a `name` that is not a string included, is skipped without
/// being stored.
///
/// # Errors
///
/// Returns [`DevcontainerParseError::UnclosedComment`] for a block comment without an end,
/// [`DevcontainerParseError::Syntax`] for text that is not JSON with comments, and
/// [`DevcontainerParseError::NotAnObject`] for JSON that is not an object. `serde_json` reads
/// a number before guru learns that it is not a string, so a `name` that is a number too large
/// for a 64-bit float is also a syntax error.
///
/// # Examples
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use guru::core::devcontainer::parse_config_name;
///
/// let text = r#"{
///     // The project's container
///     "name": "Rust",
///     "image": "mcr.microsoft.com/devcontainers/rust:1",
/// }"#;
/// assert_eq!(parse_config_name(text)?, Some("Rust".to_string()));
/// assert_eq!(parse_config_name("{}")?, None);
/// assert!(parse_config_name("[]").is_err());
/// # Ok(())
/// # }
/// ```
pub fn parse_config_name(text: &str) -> Result<Option<String>, DevcontainerParseError> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let json = strip_jsonc(text.as_bytes())?;
    let mut deserializer = serde_json::Deserializer::from_slice(&json);
    let name = deserializer
        .deserialize_map(NameVisitor)
        .map_err(|e| json_error(&e))?;
    deserializer.end().map_err(|e| json_error(&e))?;
    Ok(name)
}

/// Turns JSON with comments into plain JSON of the same length.
///
/// One pass over the bytes, outside strings, replaces each comment, and each trailing comma,
/// with spaces. A trailing comma follows a value, and only whitespace and comments separate it
/// from a `]` or `}`; a comma after `{`, `[`, `:`, or another comma stays, so that the JSON
/// parser rejects `{,}` and `[1,,]`. A `//` comment ends at a line feed or a carriage return,
/// as in the Dev Containers CLI's parser, and line breaks inside comments stay. Since nothing
/// moves, two tokens around a comment never join (`1/*x*/2` stays two numbers, which is an
/// error), and the JSON parser's lines and columns are those of the text. A comment is a run of
/// whole characters between ASCII delimiters, so the result is still UTF-8.
fn strip_jsonc(text: &[u8]) -> Result<Vec<u8>, DevcontainerParseError> {
    let mut out = text.to_vec();
    // The last comma outside a string that followed a value, with nothing but whitespace and
    // comments after it.
    let mut comma = None;
    // Whether the last token outside whitespace and comments ends a value.
    let mut after_value = false;
    let mut i = 0;
    while let Some(&byte) = out.get(i) {
        let next = out.get(i + 1).copied();
        match (byte, next) {
            (b'"', _) => {
                comma = None;
                after_value = true;
                i = string_end(&out, i);
                continue;
            }
            (b'/', Some(b'/')) => {
                let end = out
                    .get(i..)
                    .and_then(|rest| rest.iter().position(|&b| b == b'\n' || b == b'\r'))
                    .map_or(out.len(), |p| i + p);
                blank(&mut out, i..end);
                i = end;
                continue;
            }
            (b'/', Some(b'*')) => {
                // The search starts after `/*`, so `/*/` does not close itself.
                let Some(close) = out
                    .get(i + 2..)
                    .and_then(|rest| rest.windows(2).position(|w| w == b"*/"))
                else {
                    let (line, column) = position(&out, i);
                    return Err(DevcontainerParseError::UnclosedComment { line, column });
                };
                let end = i + 2 + close + 2;
                blank(&mut out, i..end);
                i = end;
                continue;
            }
            (b',', _) => {
                comma = after_value.then_some(i);
                after_value = false;
            }
            (b']' | b'}', _) => {
                if let Some(at) = comma.take() {
                    blank(&mut out, at..at + 1);
                }
                after_value = true;
            }
            (b'{' | b'[' | b':', _) => {
                comma = None;
                after_value = false;
            }
            (b' ' | b'\t' | b'\r' | b'\n', _) => {}
            _ => {
                comma = None;
                after_value = true;
            }
        }
        i += 1;
    }
    Ok(out)
}

/// The index after the string that starts with the quote at `start`, or the end of `bytes`
/// if the string has no closing quote (the JSON parser then reports it).
fn string_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Replaces the bytes of `range` with spaces, except line breaks.
fn blank(bytes: &mut [u8], range: Range<usize>) {
    for byte in bytes.get_mut(range).into_iter().flatten() {
        if *byte != b'\n' && *byte != b'\r' {
            *byte = b' ';
        }
    }
}

/// The line and column, counted from 1 and in bytes, of `index` in `bytes`.
fn position(bytes: &[u8], index: usize) -> (usize, usize) {
    let before = bytes.get(..index).unwrap_or(bytes);
    let line_start = before
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |p| p + 1);
    let line = 1 + before.iter().filter(|&&b| b == b'\n').count();
    (line, index - line_start + 1)
}

/// The error for what `serde_json` could not read.
fn json_error(error: &serde_json::Error) -> DevcontainerParseError {
    match error.classify() {
        // The parts guru reads accept any value, so only the top level can be of the wrong
        // type.
        serde_json::error::Category::Data => DevcontainerParseError::NotAnObject,
        _ => DevcontainerParseError::Syntax {
            line: error.line(),
            column: error.column(),
        },
    }
}

/// The name without the whitespace around it, cut at [`NAME_LIMIT`] grapheme clusters, or
/// `None` if it is blank. Whitespace is left out before the cut, so that it never takes the
/// place of the name's text, and again after it.
#[ensures(
    ret.as_deref().is_none_or(|name| !name.is_empty() && name.trim() == name),
    "a name is neither blank nor surrounded by whitespace"
)]
#[ensures(
    ret.as_deref().is_none_or(|name| name.graphemes(true).count() <= NAME_LIMIT),
    "a name has at most the limit's grapheme clusters"
)]
fn cut_name(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let end = name
        .grapheme_indices(true)
        .nth(NAME_LIMIT)
        .map_or(name.len(), |(end, _)| end);
    // A grapheme cluster starts at a character boundary, so `get` always finds the prefix.
    Some(name.get(..end).unwrap_or(name).trim_end().to_owned())
}

/// Reads the top-level object, keeping only the value of `name`. Other values are skipped
/// without being stored.
struct NameVisitor;

impl<'de> Visitor<'de> for NameVisitor {
    type Value = Option<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut name = None;
        while let Some(key) = map.next_key::<IsName>()? {
            if key.0 {
                name = map.next_value::<NameValue>()?.0;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(name)
    }
}

/// The value of a `name` key: the name, as [`cut_name`] leaves it, if the value is a string,
/// and `None` otherwise. An array or object is skipped as [`IgnoredAny`] skips it: without
/// building it, and without recursion however deep it is.
struct NameValue(Option<String>);

impl<'de> Deserialize<'de> for NameValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NameValueVisitor)
    }
}

/// Reads a [`NameValue`].
struct NameValueVisitor;

impl<'de> Visitor<'de> for NameValueVisitor {
    type Value = NameValue;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<NameValue, E> {
        Ok(NameValue(cut_name(name)))
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<NameValue, E> {
        Ok(NameValue(None))
    }

    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<NameValue, E> {
        Ok(NameValue(None))
    }

    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<NameValue, E> {
        Ok(NameValue(None))
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<NameValue, E> {
        Ok(NameValue(None))
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<NameValue, E> {
        Ok(NameValue(None))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<NameValue, A::Error> {
        IgnoredAny.visit_seq(seq)?;
        Ok(NameValue(None))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<NameValue, A::Error> {
        IgnoredAny.visit_map(map)?;
        Ok(NameValue(None))
    }
}

/// Whether an object key is `name`, found without storing the key.
struct IsName(bool);

impl<'de> Deserialize<'de> for IsName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;
        impl Visitor<'_> for KeyVisitor {
            type Value = IsName;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object key")
            }

            fn visit_str<E: serde::de::Error>(self, key: &str) -> Result<IsName, E> {
                Ok(IsName(key == "name"))
            }
        }
        deserializer.deserialize_str(KeyVisitor)
    }
}

/// One devcontainer configuration: its `devcontainer.json` and the name it gives itself.
///
/// # Examples
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use guru::core::devcontainer::DevcontainerConfig;
/// use guru::core::location::EnvPath;
///
/// let path = EnvPath::new("/src/app/.devcontainer/devcontainer.json")?;
/// let config = DevcontainerConfig::new(path.clone(), Some("Rust".to_string()));
/// assert_eq!(config.path(), &path);
/// assert_eq!(config.name(), Some("Rust"));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DevcontainerConfig {
    path: EnvPath,
    name: Option<String>,
}

impl DevcontainerConfig {
    /// The configuration in the file `path`, named `name`, which is kept as
    /// [`parse_config_name`] keeps a name: without the whitespace around it, cut at
    /// [`NAME_LIMIT`] grapheme clusters, and no name at all if it is blank.
    #[must_use]
    pub fn new(path: EnvPath, name: Option<String>) -> Self {
        Self {
            path,
            name: name.as_deref().and_then(cut_name),
        }
    }

    /// The configuration file.
    #[must_use]
    pub fn path(&self) -> &EnvPath {
        &self.path
    }

    /// The configuration's `name`, if it has one.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
}

/// A folder with devcontainer configurations, as discovery found it: the project root, the
/// directory the search began in, and the configurations, all in canonical form.
///
/// # Examples
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use guru::core::devcontainer::{DevcontainerConfig, DevcontainerProject};
/// use guru::core::location::EnvPath;
///
/// let root = EnvPath::new("/src/app")?;
/// let config = DevcontainerConfig::new(root.join(b".devcontainer.json")?, None);
/// let project = DevcontainerProject::new(root.clone(), root.join(b"src")?, vec![config])
///     .ok_or("a project")?;
/// assert_eq!(project.root(), &root);
/// assert_eq!(project.configs().len(), 1);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DevcontainerProject {
    root: EnvPath,
    start: EnvPath,
    configs: Vec<DevcontainerConfig>,
}

impl DevcontainerProject {
    /// The project in `root` with `configs`, found by a search that began in `start`.
    ///
    /// Discovery builds canonical paths, so no path has a `..` component, and `start` and
    /// every configuration are inside `root`. If not, this returns `None` and logs the
    /// violation (in release builds, where the contracts are not checked), so that no
    /// configuration outside the project is offered. A path is inside `root` when it begins
    /// with `root`'s components and has no `..` component: a prefix alone does not tell where
    /// `..` leads.
    ///
    /// # Panics
    ///
    /// Panics in debug and test builds if `configs` is empty, if `root` has a `..` component,
    /// if `start` is not inside `root`, or if a configuration is not inside `root` (contract
    /// violations).
    #[must_use]
    #[requires(!configs.is_empty(), "a devcontainer project has a configuration")]
    #[requires(!has_parent_component(&root), "the project root has no `..` component")]
    #[requires(within(&root, &start), "the start directory is inside the project root")]
    #[requires(
        configs.iter().all(|c| within(&root, c.path())),
        "every configuration is inside the project root"
    )]
    pub fn new(root: EnvPath, start: EnvPath, configs: Vec<DevcontainerConfig>) -> Option<Self> {
        let failed = if configs.is_empty() {
            Some("a devcontainer project has a configuration")
        } else if has_parent_component(&root) {
            Some("the project root has no `..` component")
        } else if !within(&root, &start) {
            Some("the start directory is inside the project root")
        } else if !configs.iter().all(|c| within(&root, c.path())) {
            Some("every configuration is inside the project root")
        } else {
            None
        };
        if let Some(message) = failed {
            violation::report("DevcontainerProject::new", message);
            return None;
        }
        Some(Self {
            root,
            start,
            configs,
        })
    }

    /// The folder that holds the configurations.
    #[must_use]
    pub fn root(&self) -> &EnvPath {
        &self.root
    }

    /// The directory the search began in: the working directory, inside [`Self::root`].
    #[must_use]
    pub fn start(&self) -> &EnvPath {
        &self.start
    }

    /// The configurations, in discovery order; never empty.
    #[must_use]
    pub fn configs(&self) -> &[DevcontainerConfig] {
        &self.configs
    }
}

/// Whether `path` has a `..` component, which a prefix check such as [`covers`] does not see.
fn has_parent_component(path: &EnvPath) -> bool {
    path.as_bytes().split(|&b| b == b'/').any(|c| c == b"..")
}

/// Whether `path` is `root` or below it, with no `..` component that could lead out of it.
pub(crate) fn within(root: &EnvPath, path: &EnvPath) -> bool {
    covers(root, path) && !has_parent_component(path)
}

/// When guru offers to start a project's devcontainer: the `[container] detect` setting.
///
/// # Examples
///
/// ```
/// use guru::core::devcontainer::DetectMode;
///
/// assert_eq!(DetectMode::default(), DetectMode::Auto);
/// assert_eq!(DetectMode::Always.to_string(), "always");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DetectMode {
    /// At startup without file or `+{command}` arguments, outside a container.
    #[default]
    Auto,
    /// At every startup, also inside a container.
    Always,
    /// Only when asked, with `:Container detect`.
    Never,
}

impl DetectMode {
    /// The setting's value as the configuration file writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Never => "never",
        }
    }
}

impl fmt::Display for DetectMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where guru opens a started devcontainer: the container's workspace folder `remote_folder`,
/// which is where `root` appears in the container, followed by the path of `start` below
/// `root`, so that guru opens the folder it was started in.
///
/// A path below the root that holds a `..` component could leave the root, so the workspace
/// folder alone is used then. `remote_folder` is the CLI's answer and is used as it is: only
/// components that name a folder are added to it, so the location is in whatever folder it
/// names. Returns `None`, and logs the violation, if `start` is not inside `root` (in release
/// builds, where the contract is not checked).
///
/// # Panics
///
/// Panics in debug and test builds if `start` is not inside `root` (contract violation).
///
/// # Examples
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use guru::core::devcontainer::workspace_in_container;
/// use guru::core::location::EnvPath;
///
/// let workspace = EnvPath::new("/workspaces/app")?;
/// let root = EnvPath::new("/home/me/src/app")?;
/// let start = EnvPath::new("/home/me/src/app/crates/core")?;
/// assert_eq!(
///     workspace_in_container(&workspace, &root, &start),
///     Some(EnvPath::new("/workspaces/app/crates/core")?)
/// );
/// # Ok(())
/// # }
/// ```
#[must_use]
#[contract(
    requires(covers(root, start), "the start directory is inside the project root"),
    ensures(
        ret.as_ref().is_none_or(|location| covers(remote_folder, location)),
        "the location is inside the workspace folder"
    )
)]
pub fn workspace_in_container(
    remote_folder: &EnvPath,
    root: &EnvPath,
    start: &EnvPath,
) -> Option<EnvPath> {
    if !covers(root, start) {
        violation::report(
            "workspace_in_container",
            "the start directory is inside the project root",
        );
        return None;
    }
    let below = start
        .as_bytes()
        .get(root.as_bytes().len()..)
        .unwrap_or_default();
    let mut location = remote_folder.clone();
    for component in below.split(|&b| b == b'/') {
        match component {
            b"" | b"." => {}
            b".." => return Some(remote_folder.clone()),
            name => match location.join(name) {
                Ok(joined) => location = joined,
                Err(_) => return Some(remote_folder.clone()),
            },
        }
    }
    Some(location)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> EnvPath {
        EnvPath::new(text).expect("an absolute path")
    }

    fn name(text: &str) -> Option<String> {
        parse_config_name(text).expect("a configuration guru can read")
    }

    // ----------------------------------------------------------------------------------------
    // JSON with comments
    // ----------------------------------------------------------------------------------------

    #[test]
    fn a_plain_configuration_gives_its_name() {
        assert_eq!(
            name(r#"{"name": "Rust", "image": "rust:1"}"#),
            Some("Rust".to_string())
        );
    }

    #[test]
    fn comments_outside_strings_are_left_out() {
        let text =
            "// first\n{ /* a\n block */ \"name\" /* between */ : // after\n \"Go\" }\n// end";
        assert_eq!(name(text), Some("Go".to_string()));
    }

    #[test]
    fn comment_markers_inside_strings_are_text() {
        assert_eq!(
            name(r#"{"name": "http://example.com/*not a comment*/"}"#),
            Some("http://example.com/*not a comment*/".to_string())
        );
    }

    #[test]
    fn an_escaped_quote_does_not_end_a_string() {
        assert_eq!(
            name(r#"{"name": "a \" // b", "x": "\\"}"#),
            Some("a \" // b".to_string())
        );
    }

    #[test]
    fn trailing_commas_are_allowed() {
        let text = "{\"name\": \"C\", \"a\": [1, 2, /* c */ ], \"b\": {\"c\": 1,},\n // end\n}";
        assert_eq!(name(text), Some("C".to_string()));
        // After an array, an object, a literal, and a string.
        let text = r#"{"a": [], "b": {}, "c": [true, null,], "name": "D",}"#;
        assert_eq!(name(text), Some("D".to_string()));
    }

    #[test]
    fn a_doubled_comma_is_still_an_error() {
        for text in [r#"{"a": [1,,]}"#, r#"{"a": 1,,}"#, r#"{"a": 1, /* c */ ,}"#] {
            assert!(
                matches!(
                    parse_config_name(text),
                    Err(DevcontainerParseError::Syntax { .. })
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn a_comma_that_follows_no_value_is_an_error() {
        // JSONC allows a comma after the last element, not one with no element before it.
        assert_eq!(
            parse_config_name("{,}"),
            Err(DevcontainerParseError::Syntax { line: 1, column: 2 })
        );
        for text in [
            "{ /* c */ , }",
            r#"{"a": [ /* c */ ,]}"#,
            r#"{"name": "Rust", "features": [,]}"#,
            r#"{"name": "Rust", "features": {,}}"#,
            r#"{"a":,}"#,
        ] {
            assert!(
                matches!(
                    parse_config_name(text),
                    Err(DevcontainerParseError::Syntax { .. })
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn a_byte_order_mark_is_left_out() {
        assert_eq!(name("\u{FEFF}{\"name\": \"BOM\"}"), Some("BOM".to_string()));
    }

    #[test]
    fn a_byte_order_mark_does_not_move_error_positions() {
        // guru drops the mark when it loads the file, so the first line's columns are those
        // of the text without it.
        assert_eq!(
            parse_config_name("\u{FEFF}{/*"),
            Err(DevcontainerParseError::UnclosedComment { line: 1, column: 2 })
        );
        for text in ["{/*", "{\"a\": x}", "{\n\"a\": x}", "{,}"] {
            assert_eq!(
                parse_config_name(&format!("\u{FEFF}{text}")),
                parse_config_name(text),
                "{text}"
            );
        }
    }

    #[test]
    fn only_a_leading_byte_order_mark_is_left_out() {
        for text in [" \u{FEFF}{}", "{}\u{FEFF}", "\u{FEFF}\u{FEFF}{}"] {
            assert!(
                matches!(
                    parse_config_name(text),
                    Err(DevcontainerParseError::Syntax { .. })
                ),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_line_comment_ends_at_a_carriage_return() {
        // As in the Dev Containers CLI's parser, for files with old Mac line endings.
        assert_eq!(
            name("// header\r{\"name\": \"Rust\"}"),
            Some("Rust".to_string())
        );
        assert_eq!(
            name("{\"name\": \"Rust\" // c\r}"),
            Some("Rust".to_string())
        );
        assert_eq!(
            name("{\r\n// c\r\n\"name\": \"Go\"\r\n}"),
            Some("Go".to_string())
        );
    }

    #[test]
    fn nested_block_comments_are_an_error() {
        // JSONC comments do not nest: the first `*/` ends the comment.
        assert!(matches!(
            parse_config_name(r#"{"name": "x" /* a /* b */ c */}"#),
            Err(DevcontainerParseError::Syntax { .. })
        ));
    }

    #[test]
    fn an_unclosed_block_comment_is_an_error_at_its_start() {
        assert_eq!(
            parse_config_name("{\n  /* no end */\n  /* this one\n}"),
            Err(DevcontainerParseError::UnclosedComment { line: 3, column: 3 })
        );
        assert_eq!(
            parse_config_name("{/*/}"),
            Err(DevcontainerParseError::UnclosedComment { line: 1, column: 2 })
        );
    }

    #[test]
    fn a_comment_between_two_numbers_does_not_join_them() {
        assert!(matches!(
            parse_config_name(r#"{"a": 1/*x*/2}"#),
            Err(DevcontainerParseError::Syntax { .. })
        ));
    }

    #[test]
    fn error_positions_are_those_of_the_file() {
        // The error is the `x` on line 4, after a comment over three lines.
        let text = "{\n/* one\ntwo */ \"a\": 1,\n  x\n}";
        assert_eq!(
            parse_config_name(text),
            Err(DevcontainerParseError::Syntax { line: 4, column: 3 })
        );
    }

    #[test]
    fn json_that_is_not_an_object_is_not_a_configuration() {
        for text in ["[]", "\"name\"", "1", "null", "[\"Rust\"]"] {
            assert_eq!(
                parse_config_name(text),
                Err(DevcontainerParseError::NotAnObject),
                "{text}"
            );
        }
    }

    #[test]
    fn text_after_the_object_is_an_error() {
        assert!(matches!(
            parse_config_name(r#"{"name": "x"} y"#),
            Err(DevcontainerParseError::Syntax { .. })
        ));
    }

    #[test]
    fn an_unterminated_string_is_an_error() {
        assert!(matches!(
            parse_config_name(r#"{"name": "x"#),
            Err(DevcontainerParseError::Syntax { .. })
        ));
    }

    #[test]
    fn deep_nesting_never_overflows_the_stack() {
        let depth = 100_000;
        let arrays = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        let objects = format!("{}1{}", r#"{"a":"#.repeat(depth), "}".repeat(depth));
        // Values are skipped without recursion, however deep, a `name` that is not a string
        // included.
        for deep in [&arrays, &objects] {
            assert_eq!(name(&format!(r#"{{"name": {deep}}}"#)), None);
            assert_eq!(
                name(&format!(r#"{{"other": {deep}, "name": "x"}}"#)),
                Some("x".to_string())
            );
            assert_eq!(
                name(&format!(r#"{{"name": "x", "name": {deep}}}"#)),
                None,
                "the last name counts"
            );
        }
    }

    #[test]
    fn a_name_that_is_an_array_or_object_is_skipped_without_reading_its_values() {
        // Numbers inside are skipped, not converted, so one too large for a float is no
        // error, as it is none in `other`.
        for value in [
            "[1e999]",
            "{\"a\": -1e999}",
            "[1, {\"name\": \"inner\"}, [\"x\"]]",
        ] {
            assert_eq!(name(&format!(r#"{{"name": {value}}}"#)), None, "{value}");
        }
        let many = format!("[{}0]", "0,".repeat(100_000));
        assert_eq!(name(&format!(r#"{{"name": {many}, "image": "x"}}"#)), None);
    }

    #[test]
    fn a_name_that_is_a_number_too_large_for_a_float_is_an_error() {
        // serde_json converts a number before guru learns its type; the configuration is then
        // shown without a name, as it would be if the number were read.
        assert!(matches!(
            parse_config_name(r#"{"name": 1e999}"#),
            Err(DevcontainerParseError::Syntax { .. })
        ));
        assert_eq!(name(r#"{"name": 1e308}"#), None);
    }

    // ----------------------------------------------------------------------------------------
    // Names
    // ----------------------------------------------------------------------------------------

    #[test]
    fn a_missing_name_is_none() {
        assert_eq!(name(r#"{"image": "rust:1"}"#), None);
        assert_eq!(name("{}"), None);
    }

    #[test]
    fn a_name_that_is_not_a_string_is_none() {
        for value in ["1", "null", "true", "[\"x\"]", "{\"name\": \"x\"}"] {
            assert_eq!(name(&format!(r#"{{"name": {value}}}"#)), None, "{value}");
        }
    }

    #[test]
    fn a_blank_name_is_none() {
        assert_eq!(name(r#"{"name": ""}"#), None);
        assert_eq!(name(r#"{"name": " \t "}"#), None);
        assert_eq!(name(r#"{"name": "\n\u3000\u2028"}"#), None);
        let spaces = " ".repeat(NAME_LIMIT * 3);
        assert_eq!(name(&format!(r#"{{"name": "{spaces}"}}"#)), None);
    }

    #[test]
    fn whitespace_around_a_name_is_left_out() {
        assert_eq!(name(r#"{"name": "  Rust \t"}"#), Some("Rust".to_string()));
        assert_eq!(
            name(r#"{"name": "\u3000Go\u2028"}"#),
            Some("Go".to_string())
        );
        // Whitespace inside the name stays.
        assert_eq!(
            name(r#"{"name": " Rust  stable "}"#),
            Some("Rust  stable".to_string())
        );
    }

    #[test]
    fn leading_whitespace_never_takes_the_place_of_the_name() {
        // Sixty spaces before the text once filled the limit, leaving a blank name.
        let padded = format!("{}Rust", " ".repeat(NAME_LIMIT));
        assert_eq!(
            name(&format!(r#"{{"name": "{padded}"}}"#)),
            Some("Rust".to_string())
        );
        let config = DevcontainerConfig::new(path("/a/devcontainer.json"), Some(padded));
        assert_eq!(config.name(), Some("Rust"));
    }

    #[test]
    fn a_cut_never_ends_in_whitespace() {
        // The cut falls inside the run of spaces.
        let text = format!("Rust{}x", " ".repeat(NAME_LIMIT * 2));
        assert_eq!(
            name(&format!(r#"{{"name": "{text}"}}"#)),
            Some("Rust".to_string())
        );
        let text = format!("{} x", "y".repeat(NAME_LIMIT - 1));
        assert_eq!(
            name(&format!(r#"{{"name": "{text}"}}"#)),
            Some("y".repeat(NAME_LIMIT - 1))
        );
    }

    #[test]
    fn the_last_name_counts() {
        assert_eq!(
            name(r#"{"name": "first", "name": "last"}"#),
            Some("last".to_string())
        );
    }

    #[test]
    fn a_name_keeps_escapes_and_control_characters() {
        assert_eq!(
            name(r#"{"name": "a\u001b[31mb\nc"}"#),
            Some("a\u{1b}[31mb\nc".to_string())
        );
    }

    #[test]
    fn long_names_are_cut_at_sixty_grapheme_clusters() {
        let combining = "e\u{301}".repeat(70);
        let cut = name(&format!(r#"{{"name": "{combining}"}}"#)).expect("a name");
        assert_eq!(cut.graphemes(true).count(), NAME_LIMIT);
        assert_eq!(cut, "e\u{301}".repeat(NAME_LIMIT));
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let cut = name(&format!(r#"{{"name": "{}"}}"#, family.repeat(61))).expect("a name");
        assert_eq!(cut, family.repeat(NAME_LIMIT));
        let exact = "x".repeat(NAME_LIMIT);
        assert_eq!(name(&format!(r#"{{"name": "{exact}"}}"#)), Some(exact));
    }

    #[test]
    fn a_name_in_a_file_that_does_not_parse_is_an_error() {
        assert!(parse_config_name(r#"{"name": "Rust" "image": "x"}"#).is_err());
    }

    #[test]
    fn a_configuration_cuts_its_name_as_the_parser_does() {
        let config = DevcontainerConfig::new(path("/a/devcontainer.json"), Some("y".repeat(99)));
        assert_eq!(config.name(), Some("y".repeat(NAME_LIMIT).as_str()));
        let blank = DevcontainerConfig::new(path("/a/devcontainer.json"), Some("  ".to_string()));
        assert_eq!(blank.name(), None);
    }

    // ----------------------------------------------------------------------------------------
    // Projects
    // ----------------------------------------------------------------------------------------

    fn config(file: &str) -> DevcontainerConfig {
        DevcontainerConfig::new(path(file), None)
    }

    #[test]
    fn a_project_keeps_its_root_start_and_configurations() {
        let configs = vec![
            config("/src/app/.devcontainer/devcontainer.json"),
            config("/src/app/.devcontainer/go/devcontainer.json"),
        ];
        let project = DevcontainerProject::new(path("/src/app"), path("/src/app"), configs.clone())
            .expect("a project");
        assert_eq!(project.root(), &path("/src/app"));
        assert_eq!(project.start(), &path("/src/app"));
        assert_eq!(project.configs(), configs.as_slice());
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "a devcontainer project has a configuration")]
    fn a_project_without_configurations_violates_the_contract() {
        let _ = DevcontainerProject::new(path("/src/app"), path("/src/app"), Vec::new());
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "the start directory is inside the project root")]
    fn a_project_started_outside_its_root_violates_the_contract() {
        let _ = DevcontainerProject::new(
            path("/src/app"),
            path("/src/application"),
            vec![config("/src/app/.devcontainer.json")],
        );
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "every configuration is inside the project root")]
    fn a_configuration_outside_the_root_violates_the_contract() {
        let _ = DevcontainerProject::new(
            path("/src/app"),
            path("/src/app"),
            vec![config("/etc/devcontainer.json")],
        );
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "the project root has no `..` component")]
    fn a_root_with_a_parent_component_violates_the_contract() {
        let _ = DevcontainerProject::new(
            path("/src/app/.."),
            path("/src/app/.."),
            vec![config("/src/app/../.devcontainer.json")],
        );
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "the start directory is inside the project root")]
    fn a_start_that_climbs_out_of_the_root_violates_the_contract() {
        // Its bytes begin with the root's, but it names `/etc`.
        let _ = DevcontainerProject::new(
            path("/src/app"),
            path("/src/app/a/../../../etc"),
            vec![config("/src/app/.devcontainer.json")],
        );
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "every configuration is inside the project root")]
    fn a_configuration_that_climbs_out_of_the_root_violates_the_contract() {
        let _ = DevcontainerProject::new(
            path("/src/app"),
            path("/src/app"),
            vec![
                config("/src/app/.devcontainer/devcontainer.json"),
                config("/src/app/.devcontainer/../../../etc/devcontainer.json"),
            ],
        );
    }

    #[test]
    fn names_that_only_begin_with_two_dots_are_not_parent_components() {
        let project = DevcontainerProject::new(
            path("/src/app"),
            path("/src/app/..data/x..."),
            vec![config("/src/app/..devcontainer/.../devcontainer.json")],
        );
        assert!(project.is_some());
        assert!(!has_parent_component(&path("/a/..b/c../...")));
        assert!(has_parent_component(&path("/a/..")));
        assert!(has_parent_component(&path("/../a")));
        assert!(has_parent_component(&path("/a/../")));
    }

    #[test]
    fn detect_modes_are_named_as_the_configuration_writes_them() {
        assert_eq!(DetectMode::default(), DetectMode::Auto);
        let names: Vec<String> = [DetectMode::Auto, DetectMode::Always, DetectMode::Never]
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(names, ["auto", "always", "never"]);
    }

    // ----------------------------------------------------------------------------------------
    // Where the connection opens
    // ----------------------------------------------------------------------------------------

    #[test]
    fn the_root_opens_the_workspace_folder() {
        assert_eq!(
            workspace_in_container(
                &path("/workspaces/app"),
                &path("/src/app"),
                &path("/src/app")
            ),
            Some(path("/workspaces/app"))
        );
    }

    #[test]
    fn a_subdirectory_opens_below_the_workspace_folder() {
        assert_eq!(
            workspace_in_container(
                &path("/workspaces/app"),
                &path("/src/app"),
                &path("/src/app/crates/core")
            ),
            Some(path("/workspaces/app/crates/core"))
        );
        // A root given with a final slash, and a workspace folder at `/`.
        assert_eq!(
            workspace_in_container(&path("/"), &path("/src/app/"), &path("/src/app/x")),
            Some(path("/x"))
        );
    }

    #[test]
    fn a_parent_component_below_the_root_opens_the_workspace_folder() {
        assert_eq!(
            workspace_in_container(
                &path("/workspaces/app"),
                &path("/src/app"),
                &path("/src/app/a/../../etc")
            ),
            Some(path("/workspaces/app"))
        );
    }

    #[test]
    fn empty_and_current_components_are_skipped() {
        assert_eq!(
            workspace_in_container(
                &path("/workspaces/app"),
                &path("/src/app"),
                &path("/src/app//a/./b")
            ),
            Some(path("/workspaces/app/a/b"))
        );
    }

    #[test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "contracts are checked only with debug assertions"
    )]
    #[should_panic(expected = "the start directory is inside the project root")]
    fn a_start_outside_the_root_violates_the_contract() {
        let _ = workspace_in_container(&path("/workspaces/app"), &path("/src/app"), &path("/src"));
    }
}
