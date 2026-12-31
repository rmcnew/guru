//! Remote environments, the pure side (design §10, plan M7): the state of a connection, the
//! messages between the editor core and the application's environment registry, interactive
//! authentication prompts (design Q1, G23), and the parser of the `Host` entries of
//! `~/.ssh/config`, which complete SSH host names.
//!
//! The registry creates SSH and container environments on demand and connects them lazily,
//! on their first operation; it reports every change of a connection as
//! [`RemoteEvent::Status`], which tells the core the environment's home directory, so that
//! `ssh://host/~/notes.md` can be resolved.

use std::fmt;

use zeroize::Zeroizing;

use contracts::*;

use crate::core::location::{EnvId, EnvPath};

/// What a connected environment reports about itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvInfo {
    /// The home directory, for `~/` (`ssh://host/~/notes.md`).
    pub home: Option<EnvPath>,
    /// The default directory, for a location name without a path (`ssh://host`): the home
    /// directory on SSH hosts, the working directory in containers.
    pub workdir: Option<EnvPath>,
    /// A container's verified bind mounts: directories of this machine that the container
    /// sees, so that a file open on both sides is one file (plan agent-protection §5.10).
    /// Empty for SSH hosts, and for containers whose mounts guru could not verify, whose
    /// sources may not be this machine's paths.
    pub mounts: Vec<MountMap>,
    /// Every point in the container that something is mounted on, verified or not.
    pub mount_points: Vec<EnvPath>,
}

/// A verified bind mount: a directory of this machine, and where a container sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountMap {
    /// The directory on this machine.
    pub local: EnvPath,
    /// The directory in the container.
    pub container: EnvPath,
}

impl EnvInfo {
    /// The path on this machine of `path`, a path in the container: through the longest
    /// verified mount that covers it, unless something else is mounted further down over it
    /// (a file or directory mounted on its own over part of the project), which hides the
    /// mounted directory's own file there.
    ///
    /// # Examples
    ///
    /// ```
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// use guru::core::location::EnvPath;
    /// use guru::core::remote::{EnvInfo, MountMap};
    ///
    /// let info = EnvInfo {
    ///     mounts: vec![MountMap {
    ///         local: EnvPath::new("/home/me/src/app")?,
    ///         container: EnvPath::new("/workspaces/app")?,
    ///     }],
    ///     mount_points: vec![EnvPath::new("/workspaces/app")?, EnvPath::new("/workspaces/app/.env")?],
    ///     ..EnvInfo::default()
    /// };
    /// let lib = EnvPath::new("/workspaces/app/src/lib.rs")?;
    /// assert_eq!(info.local_path(&lib), Some(EnvPath::new("/home/me/src/app/src/lib.rs")?));
    /// assert_eq!(info.local_path(&EnvPath::new("/workspaces/app/.env")?), None);
    /// assert_eq!(info.local_path(&EnvPath::new("/etc/hosts")?), None);
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn local_path(&self, path: &EnvPath) -> Option<EnvPath> {
        let (mount, rest) = self
            .mounts
            .iter()
            .filter_map(|m| Some((m, below(path.as_bytes(), m.container.as_bytes())?)))
            .max_by_key(|(m, _)| depth(m.container.as_bytes()))?;
        let mounted_at = depth(mount.container.as_bytes());
        let hidden = self.mount_points.iter().any(|point| {
            depth(point.as_bytes()) > mounted_at
                && below(path.as_bytes(), point.as_bytes()).is_some()
        });
        if hidden {
            return None;
        }
        moved(&mount.local, rest)
    }

    /// The path in the container of `local`, a path on this machine: the one that
    /// [`EnvInfo::local_path`] maps back to `local`, through the longest mount of `local`'s
    /// directories.
    ///
    /// # Examples
    ///
    /// ```
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// use guru::core::location::EnvPath;
    /// use guru::core::remote::{EnvInfo, MountMap};
    ///
    /// let info = EnvInfo {
    ///     mounts: vec![MountMap {
    ///         local: EnvPath::new("/home/me/src/app")?,
    ///         container: EnvPath::new("/workspaces/app")?,
    ///     }],
    ///     mount_points: vec![EnvPath::new("/workspaces/app")?],
    ///     ..EnvInfo::default()
    /// };
    /// let lib = EnvPath::new("/home/me/src/app/src/lib.rs")?;
    /// assert_eq!(info.container_path(&lib), Some(EnvPath::new("/workspaces/app/src/lib.rs")?));
    /// assert_eq!(info.container_path(&EnvPath::new("/home/me/notes.md")?), None);
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    #[ensures(
        ret.as_ref().is_none_or(|path| self.local_path(path).as_ref() == Some(local)),
        "a container path maps back to the same local path"
    )]
    pub fn container_path(&self, local: &EnvPath) -> Option<EnvPath> {
        self.mounts
            .iter()
            .filter_map(|m| {
                let rest = below(local.as_bytes(), m.local.as_bytes())?;
                let path = moved(&m.container, rest)?;
                (self.local_path(&path).as_ref() == Some(local)).then_some((m, path))
            })
            .max_by_key(|(m, _)| depth(m.local.as_bytes()))
            .map(|(_, path)| path)
    }
}

/// What follows `dir` in `path`, if `path` is `dir` or inside it: nothing, or text that
/// starts with `/`.
fn below<'a>(path: &'a [u8], dir: &[u8]) -> Option<&'a [u8]> {
    let dir = dir.strip_suffix(b"/").unwrap_or(dir);
    let rest = path.strip_prefix(dir)?;
    (rest.is_empty() || rest.starts_with(b"/")).then_some(rest)
}

/// How deep a directory is, by the length of its name without a final `/`.
fn depth(dir: &[u8]) -> usize {
    dir.strip_suffix(b"/").unwrap_or(dir).len()
}

/// `rest`, what followed one directory, put under `to`.
fn moved(to: &EnvPath, rest: &[u8]) -> Option<EnvPath> {
    if rest.is_empty() {
        Some(to.clone())
    } else {
        to.join(rest).ok()
    }
}

/// The state of a remote environment's connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvState {
    /// Connecting, or reconnecting.
    Connecting,
    /// Connected.
    Connected(EnvInfo),
    /// The connection was lost or closed (after being idle, design §10.1); buffers keep their
    /// text, and the next operation reconnects.
    Disconnected {
        /// Why, for people.
        reason: String,
    },
    /// Connecting failed.
    Failed {
        /// Why, for people.
        message: String,
    },
}

impl EnvState {
    /// The word the status line shows after the environment's name, if any.
    #[must_use]
    pub fn label(&self) -> Option<&'static str> {
        match self {
            EnvState::Connecting => Some("connecting"),
            EnvState::Connected(_) => None,
            EnvState::Disconnected { .. } => Some("disconnected"),
            EnvState::Failed { .. } => Some("failed"),
        }
    }
}

/// What an authentication prompt asks for (OpenSSH's `SSH_ASKPASS_PROMPT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AskpassKind {
    /// Hidden input: a password, passphrase, or one-time code.
    Secret,
    /// A yes-or-no question.
    Confirm,
    /// A notice that needs no answer, such as "touch your security key"; it closes when the
    /// connection goes on.
    Notice,
}

/// A secret the user typed: its memory is cleared when it is dropped (`zeroize`, G23), and
/// it never appears in `Debug` output.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// Wraps a secret.
    #[must_use]
    pub fn new(text: Zeroizing<String>) -> Self {
        Self(text)
    }

    /// Returns the secret's text.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// A prompt from `ssh` while it connects, relayed by the askpass helper (design Q1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskpassPrompt {
    /// The prompt's id, which the answer repeats.
    pub id: u64,
    /// The environment being connected, which the prompt names (G23).
    pub env: EnvId,
    /// The text `ssh` shows, such as `alice@build-01's password:`.
    pub text: String,
    /// What it asks for.
    pub kind: AskpassKind,
}

/// A running container, for `:Container attach`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSummary {
    /// Its name.
    pub name: String,
    /// Its image.
    pub image: String,
    /// The local folder of a devcontainer (its `devcontainer.local_folder` label).
    pub local_folder: Option<String>,
}

/// The result of `devcontainer up`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerUp {
    /// The container's id.
    pub container: String,
    /// The folder of the workspace inside the container.
    pub workspace: Option<String>,
}

/// A message from the environment registry to the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteEvent {
    /// An environment's connection changed.
    Status {
        /// The environment.
        env: EnvId,
        /// Its new state.
        state: EnvState,
    },
    /// The host aliases of `~/.ssh/config`, for completion.
    SshHosts(Vec<String>),
    /// `ssh` asks something while connecting; answered with [`RemoteCommand::AskpassAnswer`].
    Askpass(AskpassPrompt),
    /// A prompt is no longer wanted: the connection went on or gave up.
    AskpassClosed {
        /// The prompt.
        id: u64,
    },
    /// The running containers, for `:Container attach`.
    Containers(Result<Vec<ContainerSummary>, String>),
    /// Output of `:Container up`, for its log.
    ContainerUpLog(String),
    /// `:Container up` ended.
    ContainerUpDone(Result<ContainerUp, String>),
}

/// A command from the core to the environment registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteCommand {
    /// Connect, if not connected; the answer is [`RemoteEvent::Status`].
    Connect(EnvId),
    /// Close the connection and connect again (`:Remote reconnect`).
    Reconnect(EnvId),
    /// Close the connection (`:Remote disconnect`); the next operation reconnects.
    Disconnect(EnvId),
    /// The answer to a [`RemoteEvent::Askpass`] prompt; `None` if it was cancelled.
    AskpassAnswer {
        /// The prompt.
        id: u64,
        /// What the user typed, or `yes` to a question.
        answer: Option<Secret>,
    },
    /// List the running containers; the answer is [`RemoteEvent::Containers`].
    ListContainers,
    /// Start a devcontainer with the Dev Containers CLI (`:Container up`); the answers are
    /// [`RemoteEvent::ContainerUpLog`] and [`RemoteEvent::ContainerUpDone`].
    ContainerUp {
        /// The local workspace folder.
        workspace: EnvPath,
        /// Its `devcontainer.json`, if not the one the CLI finds.
        config: Option<EnvPath>,
    },
    /// The remote environments whose files the windows of all tab pages show, sorted, sent
    /// whenever they change: their connections are not closed for being idle.
    Shown(Vec<EnvId>),
}

/// Returns the host aliases that the `Host` lines of an OpenSSH client configuration name,
/// without patterns (`*`, `?`) and negations (`!`), and only names that location names accept
/// (G24), in the order they appear and without repeats.
///
/// # Examples
///
/// ```
/// use guru::core::remote::ssh_config_hosts;
///
/// let config = "Host build-01 build-02\n  HostName 10.0.0.1\nHost *.corp !x\nhost Dev\n";
/// assert_eq!(ssh_config_hosts(config), ["build-01", "build-02", "Dev"]);
/// ```
#[must_use]
pub fn ssh_config_hosts(text: &str) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        // Keywords are case-insensitive and may be followed by `=` (`ssh_config(5)`).
        let Some((keyword, rest)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        if !keyword.eq_ignore_ascii_case("host") {
            continue;
        }
        let names = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
        for name in config_words(names) {
            // A quoted name with a space in it fails the check of location names.
            let pattern = name.contains(['*', '?', '!']);
            let valid =
                crate::core::location::EnvName::new(crate::core::location::NameKind::Host, &name)
                    .is_ok();
            if !pattern && valid && !hosts.contains(&name) {
                hosts.push(name);
            }
        }
    }
    hosts
}

/// The arguments of an `ssh_config` line, split as OpenSSH splits them (review M7 L-1): at
/// spaces and tabs outside quotes (`"` or `'`, which may start anywhere in a word), with a `\`
/// before a quote, a `\`, or (outside quotes) a space taking it as it is; a `#` that starts a
/// word starts a comment, which ends the line.
fn config_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|&c| c == ' ' || c == '\t').is_some() {}
        if matches!(chars.peek(), None | Some('#')) {
            return words;
        }
        let mut word = String::new();
        let mut quote = None;
        while let Some(c) = chars.next() {
            let escaped = c == '\\'
                && match chars.peek() {
                    Some('\'' | '"' | '\\') => true,
                    Some(' ') => quote.is_none(),
                    _ => false,
                };
            match (c, quote) {
                _ if escaped => word.extend(chars.next()),
                (' ' | '\t', None) => break,
                ('"' | '\'', None) => quote = Some(c),
                (c, Some(q)) if c == q => quote = None,
                _ => word.push(c),
            }
        }
        words.push(word);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str) -> EnvPath {
        EnvPath::new(path).expect("absolute")
    }

    fn mapped(mounts: &[(&str, &str)], others: &[&str]) -> EnvInfo {
        EnvInfo {
            mounts: mounts
                .iter()
                .map(|(local, container)| MountMap {
                    local: at(local),
                    container: at(container),
                })
                .collect(),
            mount_points: mounts
                .iter()
                .map(|(_, container)| at(container))
                .chain(others.iter().map(|p| at(p)))
                .collect(),
            ..EnvInfo::default()
        }
    }

    #[test]
    fn container_paths_map_through_the_longest_verified_mount() {
        let info = mapped(
            &[
                ("/home/me/src/app", "/workspaces/app/"),
                ("/srv/data", "/workspaces/app/data"),
            ],
            &[],
        );
        let local = |p: &str| info.local_path(&at(p)).map(|p| p.to_string());
        assert_eq!(
            local("/workspaces/app").as_deref(),
            Some("/home/me/src/app")
        );
        assert_eq!(
            local("/workspaces/app/src/lib.rs").as_deref(),
            Some("/home/me/src/app/src/lib.rs")
        );
        assert_eq!(
            local("/workspaces/app/data/x.csv").as_deref(),
            Some("/srv/data/x.csv")
        );
        // A name that starts the same is another directory.
        assert_eq!(local("/workspaces/app2/lib.rs"), None);
        assert_eq!(local("/workspaces"), None);
        assert_eq!(
            EnvInfo::default().local_path(&at("/workspaces/app/a")),
            None
        );
    }

    #[test]
    fn something_mounted_further_down_hides_the_mounted_directory_s_file() {
        let info = mapped(
            &[("/home/me/src/app", "/workspaces/app")],
            &["/workspaces/app/.env", "/workspaces/app/secrets"],
        );
        assert_eq!(info.local_path(&at("/workspaces/app/.env")), None);
        assert_eq!(info.local_path(&at("/workspaces/app/secrets/key")), None);
        assert_eq!(
            info.local_path(&at("/workspaces/app/.envrc")),
            Some(at("/home/me/src/app/.envrc"))
        );
        // And the other way round: the local file there is not the container's.
        assert_eq!(info.container_path(&at("/home/me/src/app/.env")), None);
        assert_eq!(
            info.container_path(&at("/home/me/src/app/secrets/key")),
            None
        );
    }

    #[test]
    fn local_paths_map_to_the_container_path_that_maps_back() {
        let info = mapped(
            &[
                ("/home/me/src/app", "/workspaces/app"),
                ("/home/me/src/app/docs", "/docs"),
                ("/home/me/src", "/src"),
            ],
            &["/src/app/target"],
        );
        let container = |p: &str| info.container_path(&at(p)).map(|p| p.to_string());
        // The longest mount of the local directories wins.
        assert_eq!(
            container("/home/me/src/app/docs/a.md").as_deref(),
            Some("/docs/a.md")
        );
        assert_eq!(
            container("/home/me/src/app/lib.rs").as_deref(),
            Some("/workspaces/app/lib.rs")
        );
        assert_eq!(
            container("/home/me/src/other/x").as_deref(),
            Some("/src/other/x")
        );
        assert_eq!(container("/home/me/notes.md"), None);
        for path in [
            "/home/me/src/app/docs/a.md",
            "/home/me/src/app/lib.rs",
            "/home/me/src/x",
        ] {
            let inside = info.container_path(&at(path)).expect("mapped");
            assert_eq!(info.local_path(&inside), Some(at(path)), "{path}");
        }
    }

    #[test]
    fn host_lines_are_read_with_any_case_and_equals_signs() {
        let config = "# comment\nHOST=a\n  host  b \"c\"\nMatch host d\nHost e\nHost a\n";
        assert_eq!(ssh_config_hosts(config), ["a", "b", "c", "e"]);
    }

    #[test]
    fn host_lines_lose_comments_and_keep_quoted_words_whole() {
        // Review M7 L-1: a quoted name with a space became two names, and the words of a
        // comment became names.
        let config = "Host \"my box\" prod # the build box\n\
                      Host 'q'uoted mid#dle #gone\n\
                      Host a\\ b \"c\"d\tlast\n";
        // A `#` inside a word is part of it, as OpenSSH reads it.
        assert_eq!(
            ssh_config_hosts(config),
            ["prod", "quoted", "mid#dle", "cd", "last"]
        );
        assert_eq!(
            config_words(r#"a\ b "c d" 'e"f' g\"h #x"#),
            ["a b", "c d", "e\"f", "g\"h"]
        );
        assert!(config_words("  # all comment").is_empty());
    }

    #[test]
    fn hosts_that_would_be_options_are_left_out() {
        assert_eq!(ssh_config_hosts("Host -oProxyCommand=x ok\n"), ["ok"]);
    }

    #[test]
    fn secrets_stay_out_of_debug_output() {
        let secret = Secret::new(Zeroizing::new("hunter2".to_owned()));
        let command = RemoteCommand::AskpassAnswer {
            id: 1,
            answer: Some(secret.clone()),
        };
        assert!(!format!("{command:?}").contains("hunter2"));
        assert_eq!(secret.expose(), "hunter2");
    }
}
