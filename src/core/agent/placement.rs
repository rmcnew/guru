//! Where an agent may run (plan agent-protection §5).
//!
//! Agents run only in a devcontainer or on an SSH host, never in the local environment, where
//! they could read the user's files and credentials and change guru's own settings. An
//! [`AgentHost`] is an environment that may hold an agent: it can be made only from an SSH host
//! or a container id, so code that starts an agent, an agent's command, or an agent's sign-in
//! from one cannot be handed the local machine without a conversion that fails.
//!
//! The editor core refuses a local working directory before it creates a session. Below it,
//! the ACP service resolves an `AgentHost` only through `env::AgentEnvs`, which checks again
//! that the environment it gets is not the local one, and the event loop checks an agent's
//! sign-in job before it hands over the terminal (`core::event::check_shell_job`).
//!
//! Before an agent starts, its environment reports [`HostFacts`] about itself, and [`assess`],
//! a pure function, decides: a container must be a devcontainer that hands nothing of this
//! machine's control over, and is asked about when it weakens its isolation; an SSH host must
//! not be this machine, nor share its home directory or guru's directories. A check that could
//! not run refuses.

use std::fmt;
use std::path::{Path, PathBuf};

use contracts::ensures;

use crate::core::location::{ContainerName, EnvId, EnvPath, SshHost};
use crate::core::text::make_visible;

/// An environment that may hold an agent: an SSH host or a container, never the local machine.
///
/// It is made only with [`TryFrom<EnvId>`], which refuses [`EnvId::Local`]; there is no
/// `Default`, because `EnvId`'s default is the local machine.
///
/// # Examples
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use guru::core::agent::placement::{AgentHost, PlacementError};
/// use guru::core::location::EnvId;
///
/// let host = AgentHost::try_from("container://app".parse::<EnvId>()?)?;
/// assert_eq!(host.to_string(), "container://app");
/// assert!(!host.as_env_id().is_local());
/// assert_eq!(AgentHost::try_from(EnvId::Local), Err(PlacementError::Local));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgentHost(EnvId);

impl AgentHost {
    /// Returns the environment's id, for resolving it and for the locations of its files.
    #[must_use]
    pub fn as_env_id(&self) -> &EnvId {
        &self.0
    }
}

impl TryFrom<EnvId> for AgentHost {
    type Error = PlacementError;

    /// Accepts an SSH host or a container.
    ///
    /// The id comes from the user's working directory, which is input, so a local id is an
    /// error rather than a contract violation.
    ///
    /// # Errors
    ///
    /// Returns [`PlacementError::Local`] for [`EnvId::Local`].
    fn try_from(env: EnvId) -> Result<Self, PlacementError> {
        match env {
            EnvId::Local => Err(PlacementError::Local),
            EnvId::Ssh(_) | EnvId::Container(_) => Ok(AgentHost(env)),
        }
    }
}

impl fmt::Display for AgentHost {
    /// Shows the id as `ssh://…` or `container://…`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What an environment reports about itself before an agent runs there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFacts {
    /// The machine guru runs on: always refused.
    Local,
    /// An SSH host, with the probes of guru's directories and the home directory.
    Ssh(SshFacts),
    /// A container, from `inspect` and this machine's view of its mounts.
    Container(ContainerFacts),
}

impl HostFacts {
    /// Whether these facts are of the kind of environment `env` is.
    #[must_use]
    pub fn is_of(&self, env: &EnvId) -> bool {
        matches!(
            (self, env),
            (HostFacts::Local, EnvId::Local)
                | (HostFacts::Ssh(_), EnvId::Ssh(_))
                | (HostFacts::Container(_), EnvId::Container(_))
        )
    }
}

/// Whether an SSH host could read a probe file guru wrote in one of its directories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// The host read the file's token: it sees the directory.
    Matched,
    /// It did not.
    NotMatched,
}

/// The probes of an SSH host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshFacts {
    /// The host.
    pub host: SshHost,
    /// guru's private directory of SSH control sockets.
    pub control_dir: Probe,
    /// The home directory; `None` when it was skipped, because `$HOME` is unset or guru cannot
    /// write it.
    pub home: Option<Probe>,
    /// guru's state directory.
    pub state_dir: Probe,
    /// guru's configuration directory; `None` when it does not exist.
    pub config_dir: Option<Probe>,
}

/// A namespace of the host that a container may share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Namespace {
    /// The host's processes.
    Pid,
    /// The host's network.
    Network,
    /// The host's IPC.
    Ipc,
}

impl fmt::Display for Namespace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Namespace::Pid => "processes",
            Namespace::Network => "network",
            Namespace::Ipc => "IPC namespace",
        })
    }
}

/// How a container is isolated from this machine: what its engine's `HostConfig` says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Isolation {
    /// It is privileged.
    pub privileged: bool,
    /// The host namespaces it shares.
    pub namespaces: Vec<Namespace>,
    /// Its relaxed confinement: `SecurityOpt` entries such as `seccomp=unconfined`.
    pub unconfined: Vec<String>,
    /// It has host devices.
    pub devices: bool,
    /// The capabilities it adds.
    pub cap_add: Vec<String>,
}

/// A host path that a container mounts, resolved on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostMount {
    /// The host path: resolved, or normalized without the file system when `resolved` is false.
    pub source: PathBuf,
    /// Whether the path could be resolved.
    pub resolved: bool,
    /// Whether it is a Unix socket.
    pub socket: bool,
    /// Where the container sees it.
    pub destination: EnvPath,
    /// Whether the container may write it.
    pub writable: bool,
}

/// What a container's engine reports about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerFacts {
    /// Its id, 64 hex digits: what guru names it by from now on.
    pub id: String,
    /// Its name.
    pub name: ContainerName,
    /// The Dev Containers CLI made it: it carries `devcontainer.local_folder` or
    /// `devcontainer.config_file`.
    pub devcontainer: bool,
    /// The folder `devcontainer.local_folder` names, resolved, before the rules that decide
    /// whether it is the project.
    pub project: Option<PathBuf>,
    /// Its isolation settings.
    pub isolation: Isolation,
    /// Every host path it mounts.
    pub mounts: Vec<HostMount>,
}

/// One of the directories guru keeps on this machine, or the home directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuruDir {
    /// guru's configuration directory.
    Config,
    /// guru's state directory: trust records and approved configurations.
    State,
    /// guru's runtime directory.
    Runtime,
    /// guru's cache directory.
    Cache,
    /// The private directory of the askpass socket and the SSH control sockets.
    Run,
    /// The directory of the SSH control sockets.
    Control,
    /// The home directory.
    Home,
}

impl fmt::Display for GuruDir {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            GuruDir::Config => "configuration",
            GuruDir::State => "state",
            GuruDir::Runtime => "runtime",
            GuruDir::Cache => "cache",
            GuruDir::Run => "private",
            GuruDir::Control => "SSH control",
            GuruDir::Home => "home",
        })
    }
}

/// guru's directories on this machine, the home directory, and the sockets that start
/// processes here, each resolved as mount sources are.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalDirs {
    /// The home directory.
    pub home: Option<PathBuf>,
    /// guru's configuration directory.
    pub config: Option<PathBuf>,
    /// guru's state directory.
    pub state: Option<PathBuf>,
    /// guru's runtime directory.
    pub runtime: Option<PathBuf>,
    /// guru's cache directory.
    pub cache: Option<PathBuf>,
    /// The private directory of the askpass socket and the SSH control sockets.
    pub run: Option<PathBuf>,
    /// The directory of the SSH control sockets.
    pub control: Option<PathBuf>,
    /// `$SSH_AUTH_SOCK`.
    pub ssh_auth_sock: Option<PathBuf>,
    /// Sockets that start processes on this machine or reach the container engine, and
    /// directories of such sockets (`/run/user/{euid}/systemd`): a mount of one, of a path
    /// inside one, or of a directory that holds one gives control of this machine.
    pub host_control: Vec<PathBuf>,
}

impl LocalDirs {
    /// guru's own directories, with their kinds.
    pub fn guru_dirs(&self) -> impl Iterator<Item = (GuruDir, &Path)> {
        [
            (GuruDir::Config, &self.config),
            (GuruDir::State, &self.state),
            (GuruDir::Runtime, &self.runtime),
            (GuruDir::Cache, &self.cache),
            (GuruDir::Run, &self.run),
            (GuruDir::Control, &self.control),
        ]
        .into_iter()
        .filter_map(|(kind, dir)| Some((kind, dir.as_deref()?)))
    }
}

/// What a mount that holds the home directory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RootOrHome {
    /// The root directory, `/`.
    Root,
    /// The home directory.
    Home,
    /// A directory between them that holds the home directory, such as `/home`.
    AboveHome,
}

impl fmt::Display for RootOrHome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RootOrHome::Root => "the root directory",
            RootOrHome::Home => "your home directory",
            RootOrHome::AboveHome => "a directory that holds your home directory",
        })
    }
}

/// One reason a container is refused or asked about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Finding {
    /// It mounts `/`, the home directory, or a directory that contains it.
    MountsRootOrHome {
        /// The host path.
        source: PathBuf,
        /// Where the container sees it.
        destination: EnvPath,
        /// Which of them it is.
        what: RootOrHome,
    },
    /// It mounts one of guru's directories, a directory that holds one, or a file in one.
    MountsGuruDir {
        /// The host path.
        source: PathBuf,
        /// Where the container sees it.
        destination: EnvPath,
        /// The directory.
        dir: GuruDir,
    },
    /// It mounts a socket that starts processes on this machine or reaches the container
    /// engine, a directory that holds one, or a path inside a directory of such sockets.
    MountsHostControl {
        /// The host path.
        source: PathBuf,
        /// Where the container sees it.
        destination: EnvPath,
    },
    /// It is privileged.
    Privileged,
    /// It shares a namespace of the host.
    HostNamespace(Namespace),
    /// Its confinement is relaxed, by this `SecurityOpt` entry.
    Unconfined(String),
    /// It has host devices.
    Devices,
    /// It adds these capabilities.
    CapAdd(Vec<String>),
    /// It mounts `~/.ssh` or the SSH agent's socket.
    Credentials {
        /// The host path.
        source: PathBuf,
        /// Where the container sees it.
        destination: EnvPath,
    },
    /// It mounts a Unix socket.
    Socket {
        /// The host path.
        source: PathBuf,
        /// Where the container sees it.
        destination: EnvPath,
    },
    /// It mounts a host path that guru could not resolve.
    Unresolved {
        /// The host path, normalized.
        source: PathBuf,
        /// Where the container sees it.
        destination: EnvPath,
    },
    /// It mounts other host files, outside the project folder.
    HostFiles {
        /// The host path.
        source: PathBuf,
        /// Where the container sees it.
        destination: EnvPath,
    },
}

/// Whether a finding refuses a container or asks about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// The user is asked, refusing first.
    Ask,
    /// The container is refused.
    Refuse,
}

impl Finding {
    /// Whether this finding refuses the container or asks about it.
    #[must_use]
    pub fn tier(&self) -> Tier {
        match self {
            Finding::MountsRootOrHome { .. }
            | Finding::MountsGuruDir { .. }
            | Finding::MountsHostControl { .. } => Tier::Refuse,
            _ => Tier::Ask,
        }
    }

    /// The order findings are listed in: the riskiest first.
    #[must_use]
    pub fn rank(&self) -> u8 {
        match self {
            Finding::MountsRootOrHome { .. } => 0,
            Finding::MountsGuruDir { .. } => 1,
            Finding::MountsHostControl { .. } => 2,
            Finding::Privileged => 3,
            Finding::HostNamespace(_) => 4,
            Finding::Unconfined(_) => 5,
            Finding::Devices => 6,
            Finding::CapAdd(_) => 7,
            Finding::Credentials { .. } => 8,
            Finding::Socket { .. } => 9,
            Finding::Unresolved { .. } => 10,
            Finding::HostFiles { .. } => 11,
        }
    }
}

/// A path for a message, with control characters shown visibly.
fn shown(path: &Path) -> String {
    make_visible(&path.to_string_lossy()).into_owned()
}

impl fmt::Display for Finding {
    /// One line, with outside text shown visibly.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = |destination: &EnvPath| make_visible(&destination.to_string()).into_owned();
        match self {
            Finding::MountsRootOrHome {
                source,
                destination,
                what,
            } => write!(
                f,
                "it mounts {} ({what}) at {}",
                shown(source),
                at(destination)
            ),
            Finding::MountsGuruDir {
                source,
                destination,
                dir,
            } => write!(
                f,
                "it mounts {} (guru's {dir} directory) at {}",
                shown(source),
                at(destination)
            ),
            Finding::MountsHostControl {
                source,
                destination,
            } => write!(
                f,
                "it mounts {} (a socket that starts programs on this machine) at {}",
                shown(source),
                at(destination)
            ),
            Finding::Privileged => f.write_str("it is privileged"),
            Finding::HostNamespace(namespace) => write!(f, "it shares the host's {namespace}"),
            Finding::Unconfined(option) => {
                write!(f, "its confinement is relaxed: {}", make_visible(option))
            }
            Finding::Devices => f.write_str("it has host devices"),
            Finding::CapAdd(caps) => write!(
                f,
                "it adds capabilities: {}",
                make_visible(&caps.join(", "))
            ),
            Finding::Credentials {
                source,
                destination,
            } => write!(
                f,
                "it mounts {} (your SSH keys or agent) at {}",
                shown(source),
                at(destination)
            ),
            Finding::Socket {
                source,
                destination,
            } => write!(
                f,
                "it mounts the socket {} at {}",
                shown(source),
                at(destination)
            ),
            Finding::Unresolved {
                source,
                destination,
            } => write!(
                f,
                "it mounts {}, which guru could not resolve, at {}",
                shown(source),
                at(destination)
            ),
            Finding::HostFiles {
                source,
                destination,
            } => write!(f, "it mounts {} at {}", shown(source), at(destination)),
        }
    }
}

/// An answer of "Start anyway", tied to the container it was given for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acknowledged {
    /// The container's id.
    pub container_id: String,
    /// The findings the user accepted.
    pub findings: Vec<Finding>,
}

/// What the probe's output or the engine's report could not tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineProblem {
    /// The container's id is missing or not 64 hex digits.
    Id,
    /// `HostConfig` is missing or not what the engine writes.
    HostConfig,
    /// `Mounts` is missing or not what the engine writes.
    Mounts,
    /// A named volume could not be inspected.
    Volume,
    /// A named volume of the `local` driver mounts a network share, which may be served from
    /// this machine: guru cannot tell whose files it holds.
    VolumeShare,
}

impl fmt::Display for EngineProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EngineProblem::Id => "the engine reported no valid container id",
            EngineProblem::HostConfig => {
                "the engine's report of the container's settings is unreadable"
            }
            EngineProblem::Mounts => "the engine's report of the container's mounts is unreadable",
            EngineProblem::Volume => "a volume of the container could not be inspected",
            EngineProblem::VolumeShare => {
                "a volume of the container mounts a network share, which guru cannot check"
            }
        })
    }
}

/// Why the check of an environment could not run. An environment reports it inside its error
/// (`env::EnvError::host_check`), and the check then fails closed with
/// [`PlacementError::Unchecked`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckFailure {
    /// The probe's output.
    #[error("{0}")]
    Probe(ProbeError),
    /// The probe did not answer in time.
    #[error("the check timed out")]
    Timeout,
    /// A probe file could not be made on this machine.
    #[error("a probe file could not be made here: {}", std::io::Error::from(*.0))]
    LocalFile(std::io::ErrorKind),
    /// A local path is not UTF-8, which remote paths must be.
    #[error("a local path is not UTF-8")]
    NotUtf8,
    /// The engine's report.
    #[error("{0}")]
    Engine(EngineProblem),
    /// The environment failed, with this message.
    #[error("{}", make_visible(.0))]
    Env(String),
}

/// Why an agent may not run in an environment.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlacementError {
    /// The environment is the machine guru runs on.
    #[error("agents run only in a devcontainer or on an SSH host")]
    Local,
    /// A container that the Dev Containers CLI did not make.
    #[error(
        "container://{name} was not started by the Dev Containers CLI: agents run only in a \
         devcontainer or on an SSH host"
    )]
    NotDevcontainer {
        /// The container.
        name: ContainerName,
    },
    /// An SSH host that reads guru's private directory: this machine as the same user.
    #[error(
        "ssh://{host} is this machine reached as you, or shares guru's private directory \
         ({}): agents do not run in the local environment",
        shown(dir)
    )]
    SameMachine {
        /// The host.
        host: SshHost,
        /// guru's directory of SSH control sockets.
        dir: PathBuf,
    },
    /// An SSH host that shares the home directory or one of guru's directories.
    #[error("{}", shared_message(host, *dir, path))]
    SharedDirectory {
        /// The host.
        host: SshHost,
        /// Which directory.
        dir: GuruDir,
        /// Its path here.
        path: PathBuf,
    },
    /// A container that hands over control of this machine.
    #[error(
        "container://{name} gives the agent control of this machine (see the agent transcript)"
    )]
    GivesControl {
        /// The container.
        name: ContainerName,
        /// The refusing findings.
        findings: Vec<Finding>,
    },
    /// The user refused a container that weakens its isolation.
    #[error("refused: {host} weakens its isolation")]
    Refused {
        /// The container.
        host: AgentHost,
        /// The findings the user refused.
        findings: Vec<Finding>,
    },
    /// The check could not run: it fails closed.
    #[error("{}", unchecked_message(host, cause))]
    Unchecked {
        /// The environment.
        host: AgentHost,
        /// Why.
        cause: CheckFailure,
    },
}

fn shared_message(host: &SshHost, dir: GuruDir, path: &Path) -> String {
    match dir {
        GuruDir::Home => format!(
            "ssh://{host} shares your home directory with this machine ({}): an agent there \
             could change your files and guru's settings",
            shown(path)
        ),
        dir => format!(
            "ssh://{host} shares guru's {dir} directory with this machine ({}): an agent there \
             could change guru's settings and trust records",
            shown(path)
        ),
    }
}

fn unchecked_message(host: &AgentHost, cause: &CheckFailure) -> String {
    match host.as_env_id() {
        EnvId::Container(_) => format!("could not check how {host} is isolated: {cause}"),
        _ => format!("could not check whether {host} is this machine: {cause}"),
    }
}

impl PlacementError {
    /// The lines the transcript lists below the message: the findings, one per line.
    #[must_use]
    pub fn details(&self) -> Vec<String> {
        match self {
            PlacementError::GivesControl { findings, .. } => {
                let mut lines: Vec<String> = findings.iter().map(|f| format!("  - {f}")).collect();
                lines.push("agents do not run where they can reach this machine".to_owned());
                lines
            }
            PlacementError::Refused { findings, .. } => {
                findings.iter().map(|f| format!("  - {f}")).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// Why the output of an SSH host's probe cannot be read. It never holds the output or a
/// token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProbeError {
    /// More output than the probes can give.
    #[error("the probe's output is too long")]
    TooLong,
    /// Not one line for each probe.
    #[error("the probe printed {found} lines instead of {expected}")]
    Lines {
        /// The probes.
        expected: usize,
        /// The lines.
        found: usize,
    },
    /// Not UTF-8.
    #[error("the probe's output is not UTF-8")]
    NotUtf8,
}

/// The length of a probe's token: 256 bits in hex.
pub const TOKEN_LEN: usize = 64;

/// Splits the output of an SSH host's probe into one line for each of its `probes` files: the
/// file's contents, which is its token when the host could read it, or an empty line.
///
/// # Errors
///
/// Returns a [`ProbeError`] for output that is longer than `probes` tokens and their line
/// breaks, does not have one line for each probe, or is not UTF-8.
///
/// # Examples
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use guru::core::agent::placement::parse_probe_output;
///
/// let token = "ab".repeat(32);
/// let lines = parse_probe_output(format!("{token}\n\n").as_bytes(), 2)?;
/// assert_eq!(lines, [token, String::new()]);
/// assert!(parse_probe_output(b"\n", 2).is_err());
/// # Ok(())
/// # }
/// ```
pub fn parse_probe_output(output: &[u8], probes: usize) -> Result<Vec<String>, ProbeError> {
    if output.len() > (TOKEN_LEN + 1).saturating_mul(probes) {
        return Err(ProbeError::TooLong);
    }
    let text = std::str::from_utf8(output).map_err(|_| ProbeError::NotUtf8)?;
    let Some(text) = text.strip_suffix('\n') else {
        // Every probe ends its line; output without one has no complete line.
        let found = usize::from(!text.is_empty());
        return Err(ProbeError::Lines {
            expected: probes,
            found,
        });
    };
    let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    if lines.len() != probes {
        return Err(ProbeError::Lines {
            expected: probes,
            found: lines.len(),
        });
    }
    Ok(lines)
}

/// What [`assess`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assessment {
    /// The agent may start.
    Allowed,
    /// The user is asked about these findings first, the riskiest first.
    Ask(Vec<Finding>),
    /// The agent may not start.
    Refused(PlacementError),
}

/// `a` is `b`, or lies inside it, or contains it.
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// The project folder of a container: what `devcontainer.local_folder` names, if it is not
/// `/`, the home directory, or a directory that holds it or one of guru's directories, and the
/// container bind-mounts exactly that folder.
fn project_folder<'a>(facts: &'a ContainerFacts, local: &LocalDirs) -> Option<&'a Path> {
    let project = facts.project.as_deref()?;
    let wide = project == Path::new("/")
        || local
            .home
            .as_deref()
            .is_some_and(|home| home.starts_with(project))
        || local.guru_dirs().any(|(_, dir)| dir.starts_with(project));
    let mounted = facts.mounts.iter().any(|m| m.source == project);
    (!wide && mounted).then_some(project)
}

/// The findings of one mount, the refusing ones alone if it has any.
fn mount_findings(
    mount: &HostMount,
    local: &LocalDirs,
    project: Option<&Path>,
    out: &mut Vec<Finding>,
) {
    let source = &mount.source;
    let destination = &mount.destination;
    let mut refused = false;
    let root_or_home = if source == Path::new("/") {
        Some(RootOrHome::Root)
    } else {
        match local.home.as_deref() {
            Some(home) if home == source => Some(RootOrHome::Home),
            Some(home) if home.starts_with(source) => Some(RootOrHome::AboveHome),
            _ => None,
        }
    };
    if let Some(what) = root_or_home {
        // It holds guru's directories and the sockets too: this says all.
        out.push(Finding::MountsRootOrHome {
            source: source.clone(),
            destination: destination.clone(),
            what,
        });
        return;
    }
    for (dir, path) in local.guru_dirs() {
        if overlaps(source, path) {
            out.push(Finding::MountsGuruDir {
                source: source.clone(),
                destination: destination.clone(),
                dir,
            });
            refused = true;
        }
    }
    // `/run/user/{euid}/systemd` is a directory: the manager's socket is inside it.
    if local
        .host_control
        .iter()
        .any(|control| overlaps(source, control))
    {
        out.push(Finding::MountsHostControl {
            source: source.clone(),
            destination: destination.clone(),
        });
        refused = true;
    }
    if refused {
        return;
    }
    let mut asked = false;
    let keys = local
        .home
        .as_deref()
        .map(|home| home.join(".ssh"))
        .is_some_and(|ssh| overlaps(source, &ssh));
    let agent = local
        .ssh_auth_sock
        .as_deref()
        .is_some_and(|sock| overlaps(source, sock));
    if keys || agent {
        out.push(Finding::Credentials {
            source: source.clone(),
            destination: destination.clone(),
        });
        asked = true;
    }
    if mount.socket {
        out.push(Finding::Socket {
            source: source.clone(),
            destination: destination.clone(),
        });
        asked = true;
    }
    if !mount.resolved {
        out.push(Finding::Unresolved {
            source: source.clone(),
            destination: destination.clone(),
        });
        asked = true;
    }
    if !asked && !project.is_some_and(|project| source.starts_with(project)) {
        out.push(Finding::HostFiles {
            source: source.clone(),
            destination: destination.clone(),
        });
    }
}

/// Every finding of a container, the riskiest first, without repeats.
#[must_use]
pub fn container_findings(facts: &ContainerFacts, local: &LocalDirs) -> Vec<Finding> {
    let mut out = Vec::new();
    let project = project_folder(facts, local);
    for mount in &facts.mounts {
        mount_findings(mount, local, project, &mut out);
    }
    let isolation = &facts.isolation;
    if isolation.privileged {
        out.push(Finding::Privileged);
    }
    out.extend(
        isolation
            .namespaces
            .iter()
            .copied()
            .map(Finding::HostNamespace),
    );
    out.extend(
        isolation
            .unconfined
            .iter()
            .cloned()
            .map(Finding::Unconfined),
    );
    if isolation.devices {
        out.push(Finding::Devices);
    }
    if !isolation.cap_add.is_empty() {
        out.push(Finding::CapAdd(isolation.cap_add.clone()));
    }
    out.sort_by_key(Finding::rank);
    let mut seen = std::collections::HashSet::new();
    out.retain(|finding| seen.insert(finding.clone()));
    out
}

/// Whether `facts` hold a finding that refuses.
fn refuses(facts: &HostFacts, local: &LocalDirs) -> bool {
    match facts {
        HostFacts::Container(container) => container_findings(container, local)
            .iter()
            .any(|f| f.tier() == Tier::Refuse),
        _ => false,
    }
}

/// Decides whether an agent may start in the environment `facts` describe.
///
/// The local machine is always refused. An SSH host is refused when it read the probe file of
/// guru's control directory (this machine as the same user) or of the home, state, or
/// configuration directory (a shared directory). A container is refused unless the Dev
/// Containers CLI made it, and when a finding refuses; it is asked about when findings ask,
/// unless `acknowledged` is for this container's id and holds every one of them. A refusing
/// finding is never acknowledged.
///
/// # Examples
///
/// ```
/// use guru::core::agent::placement::{Assessment, HostFacts, LocalDirs, assess};
///
/// let local = LocalDirs::default();
/// assert!(matches!(assess(&HostFacts::Local, &local, None), Assessment::Refused(_)));
/// ```
#[ensures(
    matches!(facts, HostFacts::Local) -> matches!(ret, Assessment::Refused(_)),
    "the local environment is always refused"
)]
#[ensures(
    matches!(ret, Assessment::Allowed) -> !refuses(facts, local),
    "a refusing finding is never allowed"
)]
pub fn assess(
    facts: &HostFacts,
    local: &LocalDirs,
    acknowledged: Option<&Acknowledged>,
) -> Assessment {
    match facts {
        HostFacts::Local => Assessment::Refused(PlacementError::Local),
        HostFacts::Ssh(ssh) => assess_ssh(ssh, local),
        HostFacts::Container(container) => assess_container(container, local, acknowledged),
    }
}

fn assess_ssh(ssh: &SshFacts, local: &LocalDirs) -> Assessment {
    let host = ssh.host.clone();
    let path = |dir: &Option<PathBuf>| dir.clone().unwrap_or_default();
    if ssh.control_dir == Probe::Matched {
        return Assessment::Refused(PlacementError::SameMachine {
            host,
            dir: path(&local.control),
        });
    }
    let shared = [
        (ssh.home, GuruDir::Home, &local.home),
        (Some(ssh.state_dir), GuruDir::State, &local.state),
        (ssh.config_dir, GuruDir::Config, &local.config),
    ]
    .into_iter()
    .find(|(probe, _, _)| *probe == Some(Probe::Matched));
    match shared {
        Some((_, dir, at)) => Assessment::Refused(PlacementError::SharedDirectory {
            host,
            dir,
            path: path(at),
        }),
        None => Assessment::Allowed,
    }
}

fn assess_container(
    facts: &ContainerFacts,
    local: &LocalDirs,
    acknowledged: Option<&Acknowledged>,
) -> Assessment {
    if !facts.devcontainer {
        return Assessment::Refused(PlacementError::NotDevcontainer {
            name: facts.name.clone(),
        });
    }
    let (refusing, asking): (Vec<Finding>, Vec<Finding>) = container_findings(facts, local)
        .into_iter()
        .partition(|f| f.tier() == Tier::Refuse);
    if !refusing.is_empty() {
        return Assessment::Refused(PlacementError::GivesControl {
            name: facts.name.clone(),
            findings: refusing,
        });
    }
    if asking.is_empty() {
        return Assessment::Allowed;
    }
    let accepted = acknowledged.is_some_and(|ack| {
        ack.container_id == facts.id && asking.iter().all(|f| ack.findings.contains(f))
    });
    if accepted {
        Assessment::Allowed
    } else {
        Assessment::Ask(asking)
    }
}

#[cfg(test)]
mod tests;
