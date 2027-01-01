//! Containers as an [`Environment`] (design §10.4, D13, D39, plan M7.4).
//!
//! guru drives the container engine's command-line program, `podman` by default or `docker`
//! (`[container] engine`), so that the user's engine configuration applies. On connecting it
//! reads the container's bind mounts, user, working directory, and home with `inspect`.
//!
//! - **Files in bind mounts** are read through their host paths, which is fast; each path is
//!   opened one component at a time without following links (`env::hostpath`, G22), and a
//!   path with a link goes through the container. Writes use the host path only when the file
//!   and its directory belong to the user guru runs as; otherwise they happen inside the
//!   container, as its user, so that ownership stays right (rootless engines, a `remoteUser`
//!   with another id).
//! - **Other files** are handled inside the container with POSIX tools (`sh`, `cat`, `ls`,
//!   `mkdir`, `mv`, `rm`, `chmod`, `test`; BusyBox has them), each path passed as a positional
//!   parameter, never inside script text. Sizes come from `ls -ln`; these files report no
//!   modification time, so their changes are found by comparing BLAKE3 hashes of their
//!   contents. Images without a shell (distroless) support files in bind mounts only, and
//!   other paths fail with an error that says so.
//! - **Processes** run with `exec -i [-u user] -- id`, through the POSIX wrapper
//!   (`env::posix`) when the container has a shell, and with `-w` and `-e` otherwise. Every
//!   `exec` names the id `inspect` gave, not the name: a container made again under the same
//!   name is a lost connection, and the next use inspects it again (plan agent-protection E10).
//! - **The host check** of an agent (plan agent-protection §5.7) uses every mount `inspect`
//!   declares, the CLI's labels, and the isolation settings of `HostConfig`, read so that
//!   anything unexpected fails the check closed.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures::future::BoxFuture;
use futures::{FutureExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

use super::hostpath::{self, Beneath, HostError, HostWrite};
use super::posix;
use super::{
    ByteStream, Child, ChildControl, CommandSpec, DirEntry, EnvError, EnvErrorKind, EnvId, EnvInfo,
    EnvOp, EnvPath, EnvState, Environment, FileKind, FileStat, ProcessStatus, RemoveKind,
    StatusSink, StdioSpec, WriteMethod, WriteOptions, WriteReport,
};
use crate::core::agent::placement::{
    CheckFailure, ContainerFacts, EngineProblem, HostFacts, HostMount, Isolation, LocalDirs,
    Namespace,
};
use crate::core::location::ContainerName;
use crate::core::remote::MountMap;

/// Size of the chunks a file is read in.
const READ_CHUNK: usize = 64 * 1024;

/// The most bytes read from a tool's output that is not a file's contents.
const OUTPUT_LIMIT: u64 = 16 * 1024 * 1024;

/// The most bytes of a tool's error output kept.
const ERROR_LIMIT: u64 = 64 * 1024;

/// How long `inspect` and the small tool runs may take.
const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

/// Exit codes the scripts below use to say what went wrong.
const NOT_FOUND: i32 = 3;
const IS_A_DIRECTORY: i32 = 4;
const NOT_REGULAR: i32 = 5;
const NOT_A_DIRECTORY: i32 = 6;
const EXISTS: i32 = 17;
const DENIED: i32 = 13;

/// `stat`: the kind, whether the user may write it, and `ls -lnd`.
const STAT: &str = r#"if [ -d "$1" ]; then k=d; elif [ -f "$1" ]; then k=f; elif [ -e "$1" ]; then k=o; else exit 3; fi
if [ -w "$1" ]; then w=w; else w=r; fi
printf '%s %s\n' "$k" "$w"
ls -lnd -- "$1""#;

/// A regular file's contents.
const READ: &str = r#"if [ ! -f "$1" ]; then if [ -d "$1" ]; then exit 4; elif [ -e "$1" ]; then exit 5; else exit 3; fi; fi
exec cat -- "$1""#;

/// A directory's entries: a kind letter and the name, each ended by a NUL byte.
const LIST: &str = r#"if [ ! -d "$1" ]; then if [ -e "$1" ]; then exit 6; else exit 3; fi; fi
cd -- "$1" || exit 13
for f in .* *; do
  case $f in .|..) continue;; esac
  if [ -L "$f" ]; then t=l; elif [ -d "$f" ]; then t=d; elif [ -f "$f" ]; then t=f; elif [ -e "$f" ]; then t=o; else continue; fi
  printf '%s%s\000' "$t" "$f"
done"#;

const MKDIR: &str = r#"if [ -e "$1" ] || [ -L "$1" ]; then exit 17; fi
mkdir -- "$1" 2>/dev/null && exit 0
d=$(dirname -- "$1"); if [ -d "$d" ]; then exit 13; fi; exit 3"#;

const RENAME: &str = r#"if [ ! -e "$1" ] && [ ! -L "$1" ]; then exit 3; fi
mv -f -- "$1" "$2""#;

const REMOVE_FILE: &str = r#"if [ ! -e "$1" ] && [ ! -L "$1" ]; then exit 3; fi
if [ -d "$1" ] && [ ! -L "$1" ]; then exit 4; fi
rm -f -- "$1""#;

const REMOVE_DIR: &str = r#"if [ ! -d "$1" ]; then exit 3; fi
rmdir -- "$1""#;

const REMOVE_TREE: &str = r#"if [ ! -e "$1" ] && [ ! -L "$1" ]; then exit 3; fi
rm -rf -- "$1""#;

const CANONICAL: &str = r#"if [ ! -e "$1" ]; then exit 3; fi
if [ -d "$1" ]; then cd -P -- "$1" && pwd -P; exit; fi
r=$(readlink -f -- "$1" 2>/dev/null) && [ -n "$r" ] && { printf '%s\n' "$r"; exit 0; }
d=$(dirname -- "$1"); b=$(basename -- "$1"); cd -P -- "$d" || exit 3
p=$(pwd -P); printf '%s/%s\n' "${p%/}" "$b""#;

/// Writes standard input to `$1`, private if `$2` says so.
const WRITE_DATA: &str = r#"if [ "$2" = private ]; then umask 077; fi
exec cat > "$1""#;

/// Gives `$1` the mode `$3` (if any) and renames it over `$2`.
const REPLACE: &str = r#"if [ -n "$3" ]; then chmod "$3" "$1" || exit 1; fi
mv -f -- "$1" "$2""#;

/// Copies `$1` over `$2`.
const COPY: &str = r#"cat -- "$1" > "$2""#;

/// Copies `$1` to `$2`, a new file readable by its owner only: the backup of a file that may
/// be private (review M7 H-4). `set -C` refuses an existing `$2`.
const COPY_NEW: &str = r#"umask 077; set -C; cat -- "$1" > "$2""#;

/// How guru uses a container engine.
#[derive(Clone)]
pub struct ContainerOptions {
    /// The engine's program: `podman` (D39) or `docker`.
    pub engine: PathBuf,
    /// The user processes and file operations run as, instead of the container's own; a
    /// devcontainer's `remoteUser` is used by default.
    pub user: Option<String>,
    /// Where changes of the connection are reported.
    pub status: Option<StatusSink>,
}

impl Default for ContainerOptions {
    fn default() -> Self {
        Self {
            engine: PathBuf::from("podman"),
            user: None,
            status: None,
        }
    }
}

impl fmt::Debug for ContainerOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainerOptions")
            .field("engine", &self.engine)
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

/// A bind mount: a host directory seen at a path in the container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BindMount {
    pub(super) source: PathBuf,
    pub(super) destination: EnvPath,
    pub(super) writable: bool,
}

/// A mount as `inspect` declares it, verified or not, for the host check (plan
/// agent-protection §5.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Declared {
    /// A host file or directory.
    Bind {
        source: PathBuf,
        destination: EnvPath,
        writable: bool,
    },
    /// A named volume, which may bind a host directory (`volume inspect` tells).
    Volume {
        name: String,
        destination: EnvPath,
        writable: bool,
    },
}

/// What `inspect` and a first command told about the container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Inspected {
    /// The container's id, 64 hex digits: every command after inspecting names it, so that a
    /// container made again under the same name is never used unchecked (plan
    /// agent-protection E10).
    pub(super) id: String,
    /// The Dev Containers CLI made the container: it carries `devcontainer.local_folder` or
    /// `devcontainer.config_file` (plan agent-protection §5.5).
    pub(super) devcontainer: bool,
    /// The folder `devcontainer.local_folder` names, if it is absolute.
    pub(super) local_folder: Option<PathBuf>,
    /// Every mount, before verification, or what made the list unreadable.
    pub(super) declared: Result<Vec<Declared>, EngineProblem>,
    /// The isolation settings, or what made them unreadable.
    pub(super) isolation: Result<Isolation, EngineProblem>,
    /// The bind mounts whose host paths are used: after connecting, only those verified
    /// (review M7 H-1).
    pub(super) mounts: Vec<BindMount>,
    /// Every file or directory that is mounted on, verified or not: a file there cannot be
    /// replaced by renaming another over it, so it is written in place.
    pub(super) mount_points: Vec<EnvPath>,
    pub(super) user: Option<String>,
    pub(super) info: EnvInfo,
    pub(super) shell: bool,
    /// The id of the container's first process, as the engine reports it.
    pub(super) pid: Option<u32>,
    /// The container's user is the user guru runs as on the host, so that files guru makes
    /// through host paths belong to it: writes, new directories, renames, and removals may
    /// go through host paths.
    pub(super) host_writes: bool,
}

/// A container.
#[derive(Debug)]
pub struct ContainerEnv {
    id: EnvId,
    name: ContainerName,
    options: ContainerOptions,
    state: tokio::sync::Mutex<Option<Arc<Inspected>>>,
    /// The host facts of the connection they were gathered on: only success is kept, and a
    /// new connection is checked again (plan agent-protection §5.4).
    facts: tokio::sync::Mutex<Option<(Arc<Inspected>, HostFacts)>>,
    last: Mutex<Instant>,
    children: Arc<AtomicUsize>,
    connected: AtomicBool,
    /// The user guru runs as on the host, for the ownership rule of host writes.
    uid: u32,
}

static UNIQUE: AtomicU64 = AtomicU64::new(0);

fn unique_suffix() -> String {
    format!(
        "{}.{}",
        std::process::id(),
        UNIQUE.fetch_add(1, Ordering::Relaxed)
    )
}

/// The rest of `path` below `dir`, if `path` is `dir` or lies inside it.
fn below<'a>(path: &'a [u8], dir: &[u8]) -> Option<&'a [u8]> {
    let dir = dir.strip_suffix(b"/").unwrap_or(dir);
    let rest = path.strip_prefix(dir)?;
    (rest.is_empty() || rest.starts_with(b"/")).then_some(rest)
}

/// A path as the engine takes it: UTF-8 only (design §10.1).
fn text(op: EnvOp, path: &EnvPath) -> Result<String, EnvError> {
    std::str::from_utf8(path.as_bytes())
        .map(str::to_owned)
        .map_err(|_| {
            EnvError::new(
                op,
                Some(path),
                EnvErrorKind::InvalidInput,
                "container paths must be UTF-8",
            )
        })
}

/// Parses `inspect`'s JSON (the same with `podman` and `docker`).
pub(super) fn parse_inspect(json: &str) -> Result<Inspected, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("unreadable inspect output: {e}"))?;
    let container = value
        .as_array()
        .and_then(|list| list.first())
        .ok_or("the container was not found")?;
    let running = container
        .pointer("/State/Running")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if !running {
        return Err("the container is not running".to_owned());
    }
    let id = container
        .get("Id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| valid_id(id))
        .ok_or_else(|| EngineProblem::Id.to_string())?
        .to_owned();
    let label = |key: &str| {
        container
            .pointer("/Config/Labels")
            .and_then(|labels| labels.get(key))
            .and_then(serde_json::Value::as_str)
    };
    let devcontainer =
        label("devcontainer.local_folder").is_some() || label("devcontainer.config_file").is_some();
    let local_folder = label("devcontainer.local_folder")
        .filter(|folder| folder.starts_with('/'))
        .map(PathBuf::from);
    let mut mounts: Vec<BindMount> = container
        .get("Mounts")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("Type").and_then(serde_json::Value::as_str) == Some("bind"))
        .filter_map(|m| {
            let source = m.get("Source")?.as_str()?;
            let destination = EnvPath::new(m.get("Destination")?.as_str()?).ok()?;
            source.starts_with('/').then(|| BindMount {
                source: PathBuf::from(source),
                destination,
                writable: m
                    .get("RW")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect();
    // The longest destination first, so that a mount inside another wins.
    mounts.sort_by_key(|m| std::cmp::Reverse(m.destination.as_bytes().len()));
    // The engine mounts its own files on these three, if it made them.
    let engine_files = [
        ("HostsPath", "/etc/hosts"),
        ("ResolvConfPath", "/etc/resolv.conf"),
        ("HostnamePath", "/etc/hostname"),
    ];
    let mount_points = mounts
        .iter()
        .map(|m| m.destination.clone())
        .chain(engine_files.iter().filter_map(|(key, path)| {
            let made = container
                .get(*key)
                .and_then(serde_json::Value::as_str)
                .is_some_and(|source| !source.is_empty());
            made.then(|| EnvPath::new(*path).ok()).flatten()
        }))
        .collect();
    let config_user = container
        .pointer("/Config/User")
        .and_then(serde_json::Value::as_str)
        .filter(|u| !u.is_empty())
        .map(str::to_owned);
    let remote_user = container
        .pointer("/Config/Labels/devcontainer.metadata")
        .and_then(serde_json::Value::as_str)
        .and_then(devcontainer_user);
    let workdir = container
        .pointer("/Config/WorkingDir")
        .and_then(serde_json::Value::as_str)
        .and_then(|w| EnvPath::new(w).ok());
    let home = container
        .pointer("/Config/Env")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .find_map(|v| v.strip_prefix("HOME="))
        .and_then(|h| EnvPath::new(h).ok());
    let pid = container
        .pointer("/State/Pid")
        .and_then(serde_json::Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|&pid| pid > 0);
    Ok(Inspected {
        id,
        devcontainer,
        local_folder,
        declared: declared_mounts(container),
        isolation: isolation(container),
        mounts,
        mount_points,
        user: remote_user.or(config_user),
        info: EnvInfo {
            home,
            workdir,
            ..EnvInfo::default()
        },
        shell: true,
        pid,
        host_writes: false,
    })
}

/// Whether `id` is a container id as both engines write it: 64 lowercase hex digits.
fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Every mount `inspect` declares (plan agent-protection §5.7): bind mounts and named
/// volumes. A missing `Mounts`, or one that is neither a list nor `null`, and a bind mount
/// without an absolute host path and a destination, make the list unreadable, so that the host
/// check fails closed.
fn declared_mounts(container: &serde_json::Value) -> Result<Vec<Declared>, EngineProblem> {
    let list = match container.get("Mounts") {
        Some(serde_json::Value::Null) => return Ok(Vec::new()),
        Some(serde_json::Value::Array(list)) => list,
        _ => return Err(EngineProblem::Mounts),
    };
    let mut out = Vec::with_capacity(list.len());
    for mount in list {
        let field = |key: &str| mount.get(key).and_then(serde_json::Value::as_str);
        let destination = || {
            field("Destination")
                .and_then(|d| EnvPath::new(d).ok())
                .ok_or(EngineProblem::Mounts)
        };
        // A mount that does not say is taken as writable.
        let writable = mount
            .get("RW")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        match field("Type") {
            Some("bind") => {
                let source = field("Source")
                    .filter(|s| s.starts_with('/'))
                    .ok_or(EngineProblem::Mounts)?;
                out.push(Declared::Bind {
                    source: PathBuf::from(source),
                    destination: destination()?,
                    writable,
                });
            }
            Some("volume") => {
                let name = field("Name")
                    .filter(|n| !n.is_empty())
                    .ok_or(EngineProblem::Mounts)?;
                out.push(Declared::Volume {
                    name: name.to_owned(),
                    destination: destination()?,
                    writable,
                });
            }
            // `tmpfs`, `image`, and the like hold no host files.
            Some(_) => {}
            None => return Err(EngineProblem::Mounts),
        }
    }
    Ok(out)
}

/// The isolation settings of `HostConfig` (plan agent-protection §5.7). Inside it, a missing
/// key and a `null` both mean "not set", as Podman and Docker write both; a missing or
/// non-object `HostConfig`, and a key of another type, make the settings unreadable, so that
/// the host check fails closed.
fn isolation(container: &serde_json::Value) -> Result<Isolation, EngineProblem> {
    use serde_json::Value;
    let config = container
        .get("HostConfig")
        .and_then(Value::as_object)
        .ok_or(EngineProblem::HostConfig)?;
    let get = |key: &str| config.get(key).filter(|v| !v.is_null());
    let privileged = match get("Privileged") {
        None => false,
        Some(Value::Bool(privileged)) => *privileged,
        Some(_) => return Err(EngineProblem::HostConfig),
    };
    let mut namespaces = Vec::new();
    for (key, namespace) in [
        ("PidMode", Namespace::Pid),
        ("NetworkMode", Namespace::Network),
        ("IpcMode", Namespace::Ipc),
    ] {
        match get(key) {
            None => {}
            Some(Value::String(mode)) => {
                if mode == "host" || mode.starts_with("ns:") {
                    namespaces.push(namespace);
                }
            }
            Some(_) => return Err(EngineProblem::HostConfig),
        }
    }
    let strings = |key: &str| match get(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or(EngineProblem::HostConfig)
            })
            .collect(),
        Some(_) => Err(EngineProblem::HostConfig),
    };
    let unconfined = strings("SecurityOpt")?
        .into_iter()
        .filter(|option| relaxes(option))
        .collect();
    let devices = match get("Devices") {
        None => false,
        Some(Value::Array(list)) => !list.is_empty(),
        Some(_) => return Err(EngineProblem::HostConfig),
    };
    Ok(Isolation {
        privileged,
        namespaces,
        unconfined,
        devices,
        cap_add: strings("CapAdd")?,
    })
}

/// Whether a `SecurityOpt` entry relaxes the container's confinement. It is split at the first
/// `=` or `:`, as the engines write either.
fn relaxes(option: &str) -> bool {
    let (key, value) = option.split_once(['=', ':']).unwrap_or((option, ""));
    key == "unmask"
        || matches!(
            (key, value),
            ("seccomp" | "apparmor" | "systempaths", "unconfined") | ("label", "disable")
        )
}

/// Parses `volume inspect`'s JSON (review agent-protection H-3): `Ok(Some(path))` for a
/// volume of the `local` driver that mounts something of this machine at `path`, which then
/// counts as a bind mount of it: a host directory it binds (`bind` or `rbind` in `type`, as
/// Podman writes it, or in `o`, as Docker does), or a device or image file it mounts (another
/// `type`, with `device` a path). `Ok(None)` for a volume in the engine's own storage, a
/// `tmpfs`, or a volume of another driver. A `local` volume of a network share (`device`
/// not a path here, such as `:/export` or `//server/share`, or `addr=` in `o`) is
/// [`EngineProblem::VolumeShare`], since it may be served from this machine, and an
/// unreadable report, or a bind of no path, is [`EngineProblem::Volume`].
pub(super) fn parse_volume(json: &str) -> Result<Option<PathBuf>, EngineProblem> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|_| EngineProblem::Volume)?;
    let volume = value
        .as_array()
        .and_then(|volumes| volumes.first())
        .ok_or(EngineProblem::Volume)?;
    let driver = volume
        .get("Driver")
        .and_then(serde_json::Value::as_str)
        .ok_or(EngineProblem::Volume)?;
    if driver != "local" {
        return Ok(None);
    }
    let option = |key: &str| {
        volume
            .get("Options")
            .and_then(|options| options.get(key))
            .and_then(serde_json::Value::as_str)
    };
    let mount_options = || {
        option("o")
            .into_iter()
            .flat_map(|o| o.split(','))
            .map(str::trim)
    };
    let kind = option("type").map(str::trim);
    let binds = matches!(kind, Some("bind" | "rbind"))
        || mount_options().any(|part| matches!(part, "bind" | "rbind"));
    // A path of this machine; `//server/share` names a share.
    let here = |device: &str| device.starts_with('/') && !device.starts_with("//");
    match option("device") {
        Some(device) if binds && here(device) => Ok(Some(PathBuf::from(device))),
        // It binds something, but no path guru can compare.
        _ if binds => Err(EngineProblem::Volume),
        // The engine's own storage, or memory: the device of a tmpfs is only a name.
        None => Ok(None),
        Some(_) if kind == Some("tmpfs") => Ok(None),
        Some(_) if mount_options().any(|part| part.starts_with("addr=")) => {
            Err(EngineProblem::VolumeShare)
        }
        Some(device) if here(device) => Ok(Some(PathBuf::from(device))),
        Some(_) => Err(EngineProblem::VolumeShare),
    }
}

/// Reads an engine's reports as the host check does, for the fuzz target in `tests/fuzz.rs`
/// (plan agent-protection §9): the container's id, if `inspect`'s output is accepted, and what
/// `volume inspect`'s output gives ([`parse_volume`]), `None` if the check fails on it.
#[doc(hidden)]
#[must_use]
pub fn read_engine_reports(
    inspect: &str,
    volume: &str,
) -> (Option<String>, Option<Option<PathBuf>>) {
    let id = parse_inspect(inspect).ok().map(|inspected| {
        // Reading the mounts and settings must not fail on any input either.
        let _ = (&inspected.declared, &inspected.isolation);
        inspected.id
    });
    (id, parse_volume(volume).ok())
}

/// Resolves the host paths of the container's mounts and of its project folder on this
/// machine (`hostpath::resolve_near`), and finds the mounted Unix sockets. It blocks.
fn resolved_mounts(
    binds: Vec<(PathBuf, EnvPath, bool)>,
    project: Option<PathBuf>,
) -> (Vec<HostMount>, Option<PathBuf>) {
    use std::os::unix::fs::FileTypeExt;
    let mounts = binds
        .into_iter()
        .map(|(source, destination, writable)| {
            let (source, resolved) = hostpath::resolve_near(&source);
            let socket = std::fs::metadata(&source).is_ok_and(|m| m.file_type().is_socket());
            HostMount {
                source,
                resolved,
                socket,
                destination,
                writable,
            }
        })
        .collect();
    (mounts, project.map(|p| hostpath::resolve_near(&p).0))
}

/// Whether the engine's error says it knows no container by the id it was given: the
/// container was removed, or made again under the same name with a new id.
fn gone(stderr: &str) -> bool {
    stderr.to_ascii_lowercase().contains("no such container")
}

/// The error of a container that is gone ([`gone`]).
fn gone_error(op: EnvOp, path: Option<&EnvPath>) -> EnvError {
    EnvError::new(
        op,
        path,
        EnvErrorKind::Disconnected,
        "the container was removed or made again: it is inspected again on next use",
    )
}

/// An unreadable report of the engine, as the host check's error.
fn unreadable(problem: EngineProblem) -> EnvError {
    EnvError::host_check(CheckFailure::Engine(problem))
}

/// Keeps the bind mounts whose host paths are what the container sees, and decides whether
/// writes may go through them (review M7 H-1). `uid` is the container user's id, if the
/// container told it; `own` is the user guru runs as.
fn verify_mounts(inspected: Inspected, uid: Option<u32>, own: u32) -> Inspected {
    let mut inspected = verified(inspected, uid, own);
    share_mounts(&mut inspected);
    inspected
}

/// Tells the core the verified mounts and every mount point, through which it maps files
/// open on both sides (plan agent-protection §5.10).
fn share_mounts(inspected: &mut Inspected) {
    inspected.info.mounts = inspected
        .mounts
        .iter()
        .filter_map(|m| {
            Some(MountMap {
                local: EnvPath::from_local(&m.source).ok()?,
                container: m.destination.clone(),
            })
        })
        .collect();
    inspected
        .info
        .mount_points
        .clone_from(&inspected.mount_points);
}

/// [`verify_mounts`]'s check of the mounts and of host writes.
fn verified(mut inspected: Inspected, uid: Option<u32>, own: u32) -> Inspected {
    let Some(pid) = inspected
        .pid
        .filter(|&pid| hostpath::own_mount_namespace(pid))
    else {
        inspected.mounts.clear();
        inspected.host_writes = false;
        return inspected;
    };
    inspected
        .mounts
        .retain(|m| hostpath::container_sees(pid, &m.source, m.destination.as_bytes()));
    let uid = uid.or_else(|| {
        // The user's name or id, before any group; the image's default user is root.
        let user = inspected.user.as_deref().unwrap_or("0");
        let user = user.split(':').next().unwrap_or(user);
        user.parse()
            .ok()
            .or_else(|| hostpath::container_user_id(pid, user))
    });
    inspected.host_writes = uid.and_then(|uid| hostpath::host_uid(pid, uid)) == Some(own);
    inspected
}

/// The `remoteUser` (or else `containerUser`) of a devcontainer's metadata label: a JSON array
/// of objects, of which the last that names one wins.
fn devcontainer_user(metadata: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(metadata).ok()?;
    let list = value.as_array()?;
    let find = |key: &str| {
        list.iter()
            .rev()
            .find_map(|entry| entry.get(key)?.as_str().map(str::to_owned))
    };
    find("remoteUser").or_else(|| find("containerUser"))
}

/// Parses the mode string of `ls -l` (`-rwxr-sr-t`) into permission bits.
pub(super) fn parse_mode(mode: &str) -> Option<u32> {
    let bytes = mode.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let mut out = 0u32;
    for (i, letter, bit) in [
        (1, b'r', 0o400),
        (2, b'w', 0o200),
        (4, b'r', 0o040),
        (5, b'w', 0o020),
        (7, b'r', 0o004),
        (8, b'w', 0o002),
    ] {
        if bytes.get(i) == Some(&letter) {
            out |= bit;
        }
    }
    // `x`: execute; `s`/`t`: the special bit and execute; `S`/`T`: the special bit alone.
    for (i, special, exec, set) in [
        (3, b's', 0o100, 0o4000),
        (6, b's', 0o010, 0o2000),
        (9, b't', 0o001, 0o1000),
    ] {
        match bytes.get(i).copied() {
            Some(b'x') => out |= exec,
            Some(c) if c == special => out |= exec | set,
            Some(c) if c == special.to_ascii_uppercase() => out |= set,
            _ => {}
        }
    }
    Some(out)
}

/// A tool's output: what `STAT` prints.
pub(super) fn parse_stat(out: &str) -> Option<(FileStat, u64)> {
    let mut lines = out.lines();
    let mut first = lines.next()?.split_whitespace();
    let kind = match first.next()? {
        "d" => FileKind::Directory,
        "f" => FileKind::File,
        _ => FileKind::Other,
    };
    let writable = first.next()? == "w";
    let mut fields = lines.next()?.split_whitespace();
    let mode = parse_mode(fields.next()?)?;
    let links = fields.next()?.parse().ok()?;
    let size = fields.nth(2)?.parse().unwrap_or(0);
    Some((
        FileStat {
            kind,
            size,
            // `ls` shows times to the minute at best: these files are compared by hash.
            modified: None,
            mode,
            read_only: mode & 0o222 == 0 || !writable,
            owner: None,
        },
        links,
    ))
}

/// Parses `LIST`'s output.
fn parse_list(out: &[u8]) -> Vec<DirEntry> {
    out.split(|&b| b == 0)
        .filter_map(|item| {
            let (&kind, name) = item.split_first()?;
            if name.is_empty() || std::str::from_utf8(name).is_err() {
                return None;
            }
            let kind = match kind {
                b'd' => FileKind::Directory,
                b'f' => FileKind::File,
                b'l' => FileKind::Symlink,
                _ => FileKind::Other,
            };
            Some(DirEntry {
                name: name.to_vec(),
                kind,
            })
        })
        .collect()
}

/// All of a stream's data, or its first error.
async fn collect(mut data: ByteStream) -> Result<Vec<u8>, EnvError> {
    let mut collected = Vec::new();
    while let Some(chunk) = data.next().await {
        collected.extend_from_slice(&chunk?);
    }
    Ok(collected)
}

/// The error a script's exit code stands for.
fn script_error(op: EnvOp, path: &EnvPath, code: Option<i32>, stderr: &str) -> EnvError {
    if gone(stderr) {
        return gone_error(op, Some(path));
    }
    let kind = match code {
        Some(NOT_FOUND) => EnvErrorKind::NotFound,
        Some(IS_A_DIRECTORY) => EnvErrorKind::IsADirectory,
        Some(NOT_REGULAR) => EnvErrorKind::InvalidInput,
        Some(NOT_A_DIRECTORY) => EnvErrorKind::NotADirectory,
        Some(EXISTS) => EnvErrorKind::AlreadyExists,
        Some(DENIED) => EnvErrorKind::PermissionDenied,
        _ if stderr.contains("ermission denied") => EnvErrorKind::PermissionDenied,
        _ if stderr.contains("levels of symbolic links")
            || stderr.contains("ymbolic link loop") =>
        {
            EnvErrorKind::SymlinkLoop
        }
        _ if stderr.contains("o space left") => EnvErrorKind::StorageFull,
        _ => EnvErrorKind::Other,
    };
    let message = stderr.lines().last().map_or("failed", str::trim);
    EnvError::new(op, Some(path), kind, message)
}

/// `path` without repeated or trailing slashes: the canonical form of a path whose components
/// are all real (see `hostpath::check_canonical`), which has no `.` or `..` either.
fn lexical(path: &EnvPath) -> EnvPath {
    let mut out = Vec::with_capacity(path.as_bytes().len());
    for component in path
        .as_bytes()
        .split(|&b| b == b'/')
        .filter(|c| !c.is_empty())
    {
        out.push(b'/');
        out.extend_from_slice(component);
    }
    if out.is_empty() {
        out.push(b'/');
    }
    EnvPath::new(out).unwrap_or_else(|_| path.clone())
}

/// The error of a path outside the bind mounts of a container without a shell.
fn no_shell(op: EnvOp, path: &EnvPath) -> EnvError {
    EnvError::new(
        op,
        Some(path),
        EnvErrorKind::InvalidInput,
        "the container has no shell: only files in its bind mounts can be used",
    )
}

/// Reads at most `limit` bytes of a tool's output, then closes it.
async fn bounded<R>(output: Option<R>, limit: u64) -> std::io::Result<Vec<u8>>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut read = Vec::new();
    if let Some(output) = output {
        output.take(limit).read_to_end(&mut read).await?;
    }
    Ok(read)
}

/// Keeps at most `limit` bytes of a tool's error output and drops the rest, reading it to
/// its end so that the tool never stops on a full pipe.
async fn drained<R>(output: Option<R>, limit: u64) -> std::io::Result<Vec<u8>>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut read = Vec::new();
    if let Some(mut output) = output {
        (&mut output).take(limit).read_to_end(&mut read).await?;
        tokio::io::copy(&mut output, &mut tokio::io::sink()).await?;
    }
    Ok(read)
}

/// A file being read inside a container: `cat`'s output, then its exit code.
struct InsideRead {
    child: tokio::process::Child,
    stdout: tokio::process::ChildStdout,
    errors: Option<tokio::task::JoinHandle<std::io::Result<Vec<u8>>>>,
    path: EnvPath,
    done: bool,
}

impl InsideRead {
    /// The next piece of the file, `None` at its end, or the error the read ended with. A
    /// tool that sends nothing for [`TOOL_TIMEOUT`] has stopped.
    async fn next_piece(&mut self) -> Result<Option<Bytes>, EnvError> {
        if self.done {
            return Ok(None);
        }
        let stalled = || {
            EnvError::new(
                EnvOp::Read,
                Some(&self.path),
                EnvErrorKind::Other,
                "the engine took too long",
            )
        };
        let mut piece = bytes::BytesMut::with_capacity(READ_CHUNK);
        let read = tokio::time::timeout(TOOL_TIMEOUT, self.stdout.read_buf(&mut piece)).await;
        let read = match read {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => {
                self.done = true;
                return Err(EnvError::io(EnvOp::Read, Some(&self.path), e));
            }
            Err(_) => {
                self.done = true;
                return Err(stalled());
            }
        };
        if read > 0 {
            return Ok(Some(piece.freeze()));
        }
        self.done = true;
        let status = tokio::time::timeout(TOOL_TIMEOUT, self.child.wait())
            .await
            .map_err(|_| stalled())?
            .map_err(|e| EnvError::io(EnvOp::Read, Some(&self.path), e))?;
        if status.success() {
            return Ok(None);
        }
        let errors = match self.errors.take() {
            Some(task) => task.await.ok().and_then(Result::ok).unwrap_or_default(),
            None => Vec::new(),
        };
        Err(script_error(
            EnvOp::Read,
            &self.path,
            status.code(),
            &String::from_utf8_lossy(&errors),
        ))
    }
}

/// What a finished tool run gave.
struct Output {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

impl ContainerEnv {
    /// Creates the environment for the container `name`; it connects on first use.
    #[must_use]
    pub fn new(name: ContainerName, options: ContainerOptions) -> Self {
        Self {
            id: EnvId::Container(name.clone()),
            name,
            options,
            state: tokio::sync::Mutex::new(None),
            facts: tokio::sync::Mutex::new(None),
            last: Mutex::new(Instant::now()),
            children: Arc::new(AtomicUsize::new(0)),
            connected: AtomicBool::new(false),
            uid: rustix::process::geteuid().as_raw(),
        }
    }

    fn report(&self, state: EnvState) {
        if let Some(sink) = &self.options.status {
            sink(state);
        }
    }

    fn touch(&self) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    /// What the container is like, inspecting it first if needed.
    async fn inspected(&self) -> Result<Arc<Inspected>, EnvError> {
        self.touch();
        let mut state = self.state.lock().await;
        if let Some(inspected) = &*state {
            return Ok(Arc::clone(inspected));
        }
        self.report(EnvState::Connecting);
        match self.inspect().await {
            Ok(inspected) => {
                let inspected = Arc::new(inspected);
                *state = Some(Arc::clone(&inspected));
                self.connected.store(true, Ordering::Release);
                self.report(EnvState::Connected(inspected.info.clone()));
                Ok(inspected)
            }
            Err(message) => {
                self.report(EnvState::Failed {
                    message: message.clone(),
                });
                Err(EnvError::new(
                    EnvOp::Connect,
                    None,
                    EnvErrorKind::Disconnected,
                    &message,
                ))
            }
        }
    }

    async fn inspect(&self) -> Result<Inspected, String> {
        let args: Vec<OsString> = vec![
            "inspect".into(),
            "--type".into(),
            "container".into(),
            "--".into(),
            self.name.as_str().into(),
        ];
        let out = self.engine(&args, None).await.map_err(|e| e.to_string())?;
        if out.code != Some(0) {
            return Err(out
                .stderr
                .lines()
                .last()
                .map_or_else(|| "inspect failed".to_owned(), |l| l.trim().to_owned()));
        }
        let mut inspected = parse_inspect(&String::from_utf8_lossy(&out.stdout))?;
        if let Some(user) = &self.options.user {
            inspected.user = Some(user.clone());
        }
        // Whether the container has a shell, the user's id, and the user's home directory.
        let mut probe = Self::exec_prefix(&inspected.id, false, false, inspected.user.as_deref());
        probe.extend(
            [
                "sh",
                "-c",
                r#"printf '%s\n%s' "$(id -u 2>/dev/null)" "$HOME""#,
            ]
            .map(OsString::from),
        );
        let mut uid = None;
        match self.engine(&probe, None).await {
            Ok(out) if out.code == Some(0) => {
                let text = String::from_utf8_lossy(&out.stdout);
                let (id, home) = text.split_once('\n').unwrap_or(("", text.as_ref()));
                uid = id.trim().parse::<u32>().ok();
                if let Ok(home) = EnvPath::new(home) {
                    inspected.info.home = Some(home);
                }
            }
            _ => inspected.shell = false,
        }
        if inspected
            .info
            .workdir
            .as_ref()
            .is_none_or(|w| w.as_bytes() == b"/")
        {
            // A container without a working directory starts in the workspace's mount, or else
            // the home directory.
            inspected.info.workdir = inspected
                .mounts
                .iter()
                .find(|m| m.destination.as_bytes().starts_with(b"/workspace"))
                .map(|m| m.destination.clone())
                .or_else(|| inspected.info.workdir.clone());
        }
        // Looks at `/proc`, which does not block for long, but is a file system.
        let own = self.uid;
        blocking(move || Ok::<_, HostError>(verify_mounts(inspected, uid, own)))
            .await
            .map_err(|_| "the bind mounts could not be checked".to_owned())
    }

    /// `exec [-i] [-t] [-u user] --` and `target`: the container's id once it is inspected
    /// (plan agent-protection E10).
    fn exec_prefix(target: &str, input: bool, tty: bool, user: Option<&str>) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec!["exec".into()];
        if input {
            args.push("-i".into());
        }
        if tty {
            args.push("-t".into());
        }
        if let Some(user) = user {
            args.push("-u".into());
            args.push(user.into());
        }
        args.push("--".into());
        args.push(target.into());
        args
    }

    /// Forgets the container `id` after the engine found no container with that id: it was
    /// removed, or made again under the same name. The next use inspects it again, with new
    /// facts and a new id (plan agent-protection E10).
    async fn lost(&self, id: &str, reason: &str) {
        let mut state = self.state.lock().await;
        if state.as_ref().is_some_and(|inspected| inspected.id == id) {
            *state = None;
            drop(state);
            self.connected.store(false, Ordering::Release);
            self.report(EnvState::Disconnected {
                reason: reason.to_owned(),
            });
        }
    }

    /// Whether the container `id` is gone: asked of the engine after a process could not start
    /// there, whose error output went to the caller.
    async fn is_gone(&self, id: &str) -> bool {
        let args: Vec<OsString> = ["inspect", "--type", "container", "--", id]
            .map(OsString::from)
            .to_vec();
        matches!(self.engine(&args, None).await, Ok(out) if out.code != Some(0) && gone(&out.stderr))
    }

    /// What the host check needs (plan agent-protection §5.4, §5.7), gathered once for each
    /// connection: concurrent checks wait for the first, and only success is kept.
    async fn host_facts(&self) -> Result<HostFacts, EnvError> {
        let inspected = self.inspected().await?;
        let mut cache = self.facts.lock().await;
        if let Some((seen, facts)) = &*cache
            && Arc::ptr_eq(seen, &inspected)
        {
            return Ok(facts.clone());
        }
        let isolation = inspected.isolation.clone().map_err(unreadable)?;
        let declared = inspected.declared.clone().map_err(unreadable)?;
        let mut binds = Vec::with_capacity(declared.len());
        for mount in declared {
            match mount {
                Declared::Bind {
                    source,
                    destination,
                    writable,
                } => binds.push((source, destination, writable)),
                Declared::Volume {
                    name,
                    destination,
                    writable,
                } => {
                    if let Some(source) = self.volume_device(&name).await? {
                        binds.push((source, destination, writable));
                    }
                }
            }
        }
        let project = inspected.local_folder.clone();
        let (mounts, project) = blocking(move || Ok(resolved_mounts(binds, project)))
            .await
            .map_err(|_| unreadable(EngineProblem::Mounts))?;
        let facts = HostFacts::Container(ContainerFacts {
            id: inspected.id.clone(),
            name: self.name.clone(),
            devcontainer: inspected.devcontainer,
            project,
            isolation,
            mounts,
        });
        *cache = Some((inspected, facts.clone()));
        Ok(facts)
    }

    /// The path of this machine the named volume mounts, if it mounts one ([`parse_volume`]).
    async fn volume_device(&self, name: &str) -> Result<Option<PathBuf>, EnvError> {
        let args: Vec<OsString> = ["volume", "inspect", "--", name]
            .map(OsString::from)
            .to_vec();
        let out = self.engine(&args, None).await?;
        if out.code != Some(0) {
            return Err(unreadable(EngineProblem::Volume));
        }
        parse_volume(&String::from_utf8_lossy(&out.stdout)).map_err(unreadable)
    }

    /// Runs the engine with `args` and waits, feeding `input` to it.
    async fn engine(&self, args: &[OsString], input: Option<Bytes>) -> Result<Output, EnvError> {
        let mut cmd = tokio::process::Command::new(&self.options.engine);
        cmd.args(args)
            .stdin(if input.is_some() {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            })
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| {
            EnvError::new(
                EnvOp::Connect,
                None,
                EnvErrorKind::from(e.kind()),
                &format!("{} could not start: {e}", self.options.engine.display()),
            )
        })?;
        if let (Some(mut stdin), Some(data)) = (child.stdin.take(), input) {
            tokio::spawn(async move {
                let _ = stdin.write_all(&data).await;
            });
        }
        // Both outputs are read at once, and each pipe is closed when its limit is reached,
        // so that a tool that writes more never waits on a full pipe (review M7 H-5).
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let run = async {
            let (out, err) = tokio::join!(
                bounded(stdout, OUTPUT_LIMIT + 1),
                drained(stderr, ERROR_LIMIT)
            );
            let (out, err) = (out?, err?);
            let status = child.wait().await?;
            Ok::<_, std::io::Error>((status, out, err))
        };
        let (status, stdout, stderr) = tokio::time::timeout(TOOL_TIMEOUT, run)
            .await
            .map_err(|_| {
                EnvError::new(
                    EnvOp::Process,
                    None,
                    EnvErrorKind::Other,
                    "the engine took too long",
                )
            })?
            .map_err(|e| EnvError::io(EnvOp::Process, None, e))?;
        if stdout.len() as u64 > OUTPUT_LIMIT {
            return Err(EnvError::new(
                EnvOp::Process,
                None,
                EnvErrorKind::Other,
                &format!("the output is longer than {} MiB", OUTPUT_LIMIT >> 20),
            ));
        }
        Ok(Output {
            code: status.code(),
            stdout,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }

    /// Reads a file inside the container as `cat` gives it there, piece by piece, so that a
    /// file of any size streams (review M7 H-5). The first piece is read before the stream is
    /// returned: a missing file or a directory fails here, with the script's exit code.
    async fn read_inside(&self, path: &EnvPath) -> Result<ByteStream, EnvError> {
        let inspected = self.inspected().await?;
        if !inspected.shell {
            return Err(no_shell(EnvOp::Read, path));
        }
        let mut args = Self::exec_prefix(&inspected.id, false, false, inspected.user.as_deref());
        args.extend(["sh", "-c", READ, "sh"].map(OsString::from));
        args.push(text(EnvOp::Read, path)?.into());
        let mut child = tokio::process::Command::new(&self.options.engine)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                EnvError::new(
                    EnvOp::Read,
                    Some(path),
                    EnvErrorKind::from(e.kind()),
                    &format!("{} could not start: {e}", self.options.engine.display()),
                )
            })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            EnvError::new(EnvOp::Read, Some(path), EnvErrorKind::Other, "no output")
        })?;
        let errors = tokio::spawn(drained(child.stderr.take(), ERROR_LIMIT));
        self.touch();
        let mut reader = InsideRead {
            child,
            stdout,
            errors: Some(errors),
            path: path.clone(),
            done: false,
        };
        let first = match reader.next_piece().await {
            Ok(Some(first)) => first,
            Ok(None) => return Ok(futures::stream::empty().boxed()),
            Err(error) if error.kind() == EnvErrorKind::Disconnected => {
                self.lost(&inspected.id, "the container was removed or made again")
                    .await;
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let rest = futures::stream::unfold(reader, |mut reader| async move {
            match reader.next_piece().await {
                Ok(Some(piece)) => Some((Ok(piece), reader)),
                Ok(None) => None,
                Err(error) => Some((Err(error), reader)),
            }
        });
        Ok(futures::stream::once(async move { Ok(first) })
            .chain(rest)
            .boxed())
    }

    /// Runs a POSIX script inside the container with `args` as its positional parameters.
    async fn script(
        &self,
        op: EnvOp,
        path: &EnvPath,
        script: &str,
        args: &[String],
        input: Option<Bytes>,
    ) -> Result<Output, EnvError> {
        let inspected = self.inspected().await?;
        if !inspected.shell {
            return Err(no_shell(op, path));
        }
        let mut cmd = Self::exec_prefix(
            &inspected.id,
            input.is_some(),
            false,
            inspected.user.as_deref(),
        );
        cmd.extend(["sh", "-c", script, "sh"].map(OsString::from));
        cmd.extend(args.iter().map(OsString::from));
        let out = self.engine(&cmd, input).await?;
        if out.code != Some(0) && gone(&out.stderr) {
            self.lost(&inspected.id, "the container was removed or made again")
                .await;
            return Err(gone_error(op, Some(path)));
        }
        self.touch();
        Ok(out)
    }

    /// Runs a script that must succeed.
    async fn checked(
        &self,
        op: EnvOp,
        path: &EnvPath,
        script: &str,
        args: &[String],
    ) -> Result<Vec<u8>, EnvError> {
        let out = self.script(op, path, script, args, None).await?;
        if out.code == Some(0) {
            Ok(out.stdout)
        } else {
            Err(script_error(op, path, out.code, &out.stderr))
        }
    }

    /// The host path of a container path in a bind mount, if any.
    fn host_path(inspected: &Inspected, path: &EnvPath) -> Option<(Beneath, bool)> {
        let (mount, rest) = inspected.mounts.iter().find_map(|mount| {
            Some((mount, below(path.as_bytes(), mount.destination.as_bytes())?))
        })?;
        // Something mounted further down that is not used (a file mounted on its own) hides
        // the mounted folder's own file there.
        let length = |dir: &[u8]| dir.strip_suffix(b"/").unwrap_or(dir).len();
        let depth = length(mount.destination.as_bytes());
        let hidden = inspected.mount_points.iter().any(|point| {
            length(point.as_bytes()) > depth && below(path.as_bytes(), point.as_bytes()).is_some()
        });
        if hidden {
            return None;
        }
        Beneath::new(&mount.source, rest).map(|b| (b, mount.writable))
    }

    async fn container_stat(&self, op: EnvOp, path: &EnvPath) -> Result<(FileStat, u64), EnvError> {
        let out = self.checked(op, path, STAT, &[text(op, path)?]).await?;
        parse_stat(&String::from_utf8_lossy(&out)).ok_or_else(|| {
            EnvError::new(
                op,
                Some(path),
                EnvErrorKind::Other,
                "unreadable `ls -ln` output",
            )
        })
    }

    /// Changes a file through its host path if that may be used (review M7 H-1): the mount is
    /// verified and writable, and the container's user is the user guru runs as. `None` if
    /// the container must do it: the path has a link, or the host refused where the
    /// container user may have more rights and a shell can try.
    async fn host_change<F>(
        &self,
        op: EnvOp,
        path: &EnvPath,
        other: Option<&EnvPath>,
        change: F,
    ) -> Option<Result<(), EnvError>>
    where
        F: FnOnce(&Beneath, Option<&Beneath>) -> Result<(), HostError> + Send + 'static,
    {
        let inspected = self.inspected().await.ok()?;
        if !inspected.host_writes {
            return None;
        }
        let (at, writable) = Self::host_path(&inspected, path)?;
        let other = match other {
            Some(other) => match Self::host_path(&inspected, other)? {
                (beneath, true) => Some(beneath),
                (_, false) => return None,
            },
            None => None,
        };
        if !writable {
            return None;
        }
        match blocking(move || change(&at, other.as_ref())).await {
            Ok(()) => Some(Ok(())),
            Err(HostError::Link) => None,
            Err(HostError::Io(e))
                if e.kind() == std::io::ErrorKind::PermissionDenied && inspected.shell =>
            {
                None
            }
            Err(HostError::Io(e)) => Some(Err(EnvError::io(op, Some(path), e))),
        }
    }

    async fn host_stat(&self, path: &EnvPath) -> Option<Result<FileStat, EnvError>> {
        let inspected = self.inspected().await.ok()?;
        let (beneath, _) = Self::host_path(&inspected, path)?;
        let result = blocking(move || hostpath::stat(&beneath)).await;
        match result {
            Err(HostError::Link) => None,
            Err(HostError::Io(e)) => Some(Err(EnvError::io(EnvOp::Stat, Some(path), e))),
            Ok(stat) => Some(Ok(FileStat {
                kind: stat.kind,
                size: stat.size,
                modified: stat.modified,
                mode: stat.mode,
                read_only: stat.mode & 0o222 == 0,
                owner: None,
            })),
        }
    }

    /// Writes a file as [`Environment::write_stream`] describes: through the host path where
    /// the ownership rules allow, otherwise inside the container.
    async fn write(
        &self,
        path: &EnvPath,
        data: ByteStream,
        options: &WriteOptions,
    ) -> Result<WriteReport, EnvError> {
        let inspected = self.inspected().await?;
        if let Some((beneath, true)) = Self::host_path(&inspected, path)
            && inspected.host_writes
        {
            let uid = self.uid;
            let suffix = format!(".guru-{}.tmp", unique_suffix());
            match blocking(move || HostWrite::begin(&beneath, uid, &suffix)).await {
                Ok(Some((write, file, existing))) => {
                    let bytes = write_host(write, file, data, path).await?;
                    let stat = self.stat_file(path).await?;
                    return Ok(WriteReport {
                        target: path.clone(),
                        method: WriteMethod::Replaced,
                        created: existing.is_none(),
                        bytes,
                        stat,
                    });
                }
                Err(HostError::Io(e)) => return Err(EnvError::io(EnvOp::Write, Some(path), e)),
                // Not the user's file, or a path with a link: the container writes it.
                Ok(None) | Err(HostError::Link) => {}
            }
        }
        self.write_inside(path, data, options).await
    }

    /// Writes a file inside the container: to a temporary file that replaces the target, or
    /// in place after a backup copy for a file with hard links.
    async fn write_inside(
        &self,
        path: &EnvPath,
        data: ByteStream,
        options: &WriteOptions,
    ) -> Result<WriteReport, EnvError> {
        let existing = match self.container_stat(EnvOp::Write, path).await {
            Ok(found) => Some(found),
            Err(e) if e.kind() == EnvErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let target = match &existing {
            Some(_) => self.canonical(EnvOp::Write, path).await?,
            None => path.clone(),
        };
        match existing.as_ref().map(|(stat, _)| stat.kind) {
            Some(FileKind::Directory) => {
                return Err(EnvError::new(
                    EnvOp::Write,
                    Some(path),
                    EnvErrorKind::IsADirectory,
                    "it is a directory",
                ));
            }
            Some(FileKind::Other) => {
                return Err(EnvError::new(
                    EnvOp::Write,
                    Some(path),
                    EnvErrorKind::InvalidInput,
                    "not a regular file",
                ));
            }
            _ => {}
        }
        let target_text = text(EnvOp::Write, &target)?;
        let hard_linked = existing.as_ref().is_some_and(|(_, links)| *links > 1);
        // A dangling link is written through, which creates its target.
        let dangling = existing.is_none() && self.is_link(&target).await;
        // A file mounted on its own (review M7 H-1) cannot be renamed over.
        let mounted = existing.is_some() && self.inspected().await?.mount_points.contains(&target);
        let (method, bytes) = if hard_linked || dangling || mounted {
            let bytes = self
                .write_inside_in_place(&target, &target_text, existing.is_some(), data, options)
                .await?;
            (WriteMethod::InPlace, bytes)
        } else {
            // The data is collected first: a stream that fails must never reach the file.
            let collected = collect(data).await?;
            let bytes = collected.len() as u64;
            let dir = target.parent().unwrap_or_else(|| target.clone());
            let name = String::from_utf8_lossy(target.file_name().unwrap_or_default()).into_owned();
            let temp = dir
                .join(format!(".{name}.guru-{}.tmp", unique_suffix()).as_bytes())
                .map_err(|e| {
                    EnvError::new(
                        EnvOp::Write,
                        Some(path),
                        EnvErrorKind::InvalidInput,
                        &e.to_string(),
                    )
                })?;
            let temp_text = text(EnvOp::Write, &temp)?;
            let private = if existing.is_some() { "private" } else { "" };
            let out = self
                .script(
                    EnvOp::Write,
                    &target,
                    WRITE_DATA,
                    &[temp_text.clone(), private.to_owned()],
                    Some(Bytes::from(collected)),
                )
                .await?;
            let mode = existing
                .as_ref()
                .map(|(stat, _)| format!("{:o}", stat.mode & 0o7777))
                .unwrap_or_default();
            let replaced = if out.code == Some(0) {
                self.script(
                    EnvOp::Write,
                    &target,
                    REPLACE,
                    &[temp_text.clone(), target_text, mode],
                    None,
                )
                .await?
            } else {
                out
            };
            if replaced.code != Some(0) {
                let _ = self
                    .script(EnvOp::Remove, &temp, REMOVE_FILE, &[temp_text], None)
                    .await;
                return Err(script_error(
                    EnvOp::Write,
                    &target,
                    replaced.code,
                    &replaced.stderr,
                ));
            }
            (WriteMethod::Replaced, bytes)
        };
        let stat = self.stat_file(&target).await?;
        Ok(WriteReport {
            target,
            method,
            created: existing.is_none(),
            bytes,
            stat,
        })
    }

    /// Overwrites a file inside the container after copying it to the backup directory, and
    /// returns the number of bytes written. The data is collected after the copy is made and
    /// before the file is touched, so a stream that fails leaves the file as it was; every
    /// failure after the copy reports the backup, as the other environments do.
    async fn write_inside_in_place(
        &self,
        target: &EnvPath,
        target_text: &str,
        exists: bool,
        data: ByteStream,
        options: &WriteOptions,
    ) -> Result<u64, EnvError> {
        let backup = if exists {
            let Some(dir) = &options.backup_dir else {
                return Err(EnvError::new(
                    EnvOp::Write,
                    Some(target),
                    EnvErrorKind::PermissionDenied,
                    "it must be written in place and there is no backup directory",
                ));
            };
            let name = String::from_utf8_lossy(target.file_name().unwrap_or_default()).into_owned();
            let backup = dir
                .join(format!("{name}.{}.bak", unique_suffix()).as_bytes())
                .map_err(|e| {
                    EnvError::new(
                        EnvOp::Write,
                        Some(target),
                        EnvErrorKind::InvalidInput,
                        &e.to_string(),
                    )
                })?;
            self.checked(
                EnvOp::Write,
                target,
                COPY_NEW,
                &[target_text.to_owned(), text(EnvOp::Write, &backup)?],
            )
            .await?;
            Some(backup)
        } else {
            None
        };
        let with_backup = |error: EnvError| match &backup {
            Some(backup) => error.with_backup(backup.clone()),
            None => error,
        };
        let data = collect(data).await.map_err(with_backup)?;
        let bytes = data.len() as u64;
        let out = self
            .script(
                EnvOp::Write,
                target,
                WRITE_DATA,
                &[target_text.to_owned(), String::new()],
                Some(Bytes::from(data)),
            )
            .await
            .map_err(with_backup)?;
        if out.code == Some(0) {
            if let Some(backup) = backup {
                let _ = self
                    .script(
                        EnvOp::Remove,
                        &backup,
                        REMOVE_FILE,
                        &[text(EnvOp::Remove, &backup)?],
                        None,
                    )
                    .await;
            }
            return Ok(bytes);
        }
        let error = script_error(EnvOp::Write, target, out.code, &out.stderr);
        match backup {
            Some(backup) => {
                let _ = self
                    .script(
                        EnvOp::Write,
                        target,
                        COPY,
                        &[text(EnvOp::Write, &backup)?, target_text.to_owned()],
                        None,
                    )
                    .await;
                Err(error.with_backup(backup))
            }
            None => Err(error),
        }
    }

    async fn is_link(&self, path: &EnvPath) -> bool {
        let Ok(path_text) = text(EnvOp::Write, path) else {
            return false;
        };
        self.script(EnvOp::Write, path, r#"[ -L "$1" ]"#, &[path_text], None)
            .await
            .is_ok_and(|out| out.code == Some(0))
    }

    async fn canonical(&self, op: EnvOp, path: &EnvPath) -> Result<EnvPath, EnvError> {
        // In a verified mount, a path without links is its own canonical form, which the host
        // tells without a shell.
        if let Ok(inspected) = self.inspected().await
            && let Some((beneath, _)) = Self::host_path(&inspected, path)
        {
            match blocking(move || hostpath::check_canonical(&beneath)).await {
                Ok(()) => return Ok(lexical(path)),
                Err(HostError::Io(e)) => return Err(EnvError::io(op, Some(path), e)),
                Err(HostError::Link) => {}
            }
        }
        let out = self
            .checked(op, path, CANONICAL, &[text(op, path)?])
            .await?;
        let resolved = String::from_utf8_lossy(&out);
        EnvPath::new(resolved.trim_end_matches('\n'))
            .map_err(|e| EnvError::new(op, Some(path), EnvErrorKind::Other, &e.to_string()))
    }

    async fn stat_file(&self, path: &EnvPath) -> Result<FileStat, EnvError> {
        match self.host_stat(path).await {
            Some(result) => result,
            None => self
                .container_stat(EnvOp::Stat, path)
                .await
                .map(|(stat, _)| stat),
        }
    }

    /// Starts a process in the container.
    async fn spawn_process(&self, command: &CommandSpec) -> Result<Child, EnvError> {
        let inspected = self.inspected().await?;
        let (stdin, stdout, stderr) = command.stdio();
        let mut args = Self::exec_prefix(
            &inspected.id,
            stdin != StdioSpec::Null,
            false,
            inspected.user.as_deref(),
        );
        // The engine sets the variables from its own environment (`-e NAME`), so that their
        // values, such as an agent's keys, are on no command line (review M8 H-5).
        let at = args.len().saturating_sub(2);
        let mut options = env_options(command)?;
        if inspected.shell {
            args.splice(at..at, options);
            args.extend(
                posix::wrapped_inheriting(command)?
                    .into_iter()
                    .map(OsString::from),
            );
        } else {
            // Without a shell the engine sets the directory itself too; variables to remove
            // are not in the container's environment to begin with.
            if let Some(dir) = command.working_dir() {
                options.push("-w".into());
                options.push(text(EnvOp::Spawn, dir)?.into());
            }
            args.splice(at..at, options);
            args.push(command.program().to_os_string());
            args.extend(command.arguments().iter().cloned());
        }
        let mut cmd = tokio::process::Command::new(&self.options.engine);
        cmd.args(&args)
            .envs(command.env_vars().iter().map(|(key, value)| (key, value)))
            .stdin(local_stdio(stdin))
            .stdout(if inspected.shell {
                std::process::Stdio::piped()
            } else {
                local_stdio(stdout)
            })
            .stderr(local_stdio(stderr))
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| EnvError::io(EnvOp::Spawn, command.working_dir(), e))?;
        let mut out = child.stdout.take();
        let pid = match (inspected.shell, out.as_mut()) {
            (true, Some(out)) => match posix::read_marker(out, command).await {
                Ok(pid) => pid,
                Err(error) => {
                    if self.is_gone(&inspected.id).await {
                        self.lost(&inspected.id, "the container was removed or made again")
                            .await;
                        return Err(gone_error(EnvOp::Spawn, command.working_dir()));
                    }
                    return Err(error);
                }
            },
            _ => None,
        };
        let out: Option<super::ChildOutput> = match (stdout, out) {
            (StdioSpec::Piped, Some(out)) => Some(Box::new(out)),
            (_, Some(mut out)) => {
                tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut out, &mut tokio::io::sink()).await;
                });
                None
            }
            (_, None) => None,
        };
        let input = child.stdin.take().map(|s| Box::new(s) as super::ChildStdin);
        let err = child
            .stderr
            .take()
            .map(|s| Box::new(s) as super::ChildOutput);
        self.children.fetch_add(1, Ordering::AcqRel);
        self.touch();
        Ok(Child::new(
            input,
            out,
            err,
            Box::new(ContainerChild {
                child,
                pid,
                exited: false,
                engine: self.options.engine.clone(),
                target: inspected.id.clone(),
                user: inspected.user.clone(),
                children: Arc::clone(&self.children),
            }),
        ))
    }
}

/// Writes the data to the host's temporary file and commits it.
async fn write_host(
    write: HostWrite,
    file: std::fs::File,
    mut data: ByteStream,
    path: &EnvPath,
) -> Result<u64, EnvError> {
    let mut file = tokio::fs::File::from_std(file);
    let mut bytes = 0u64;
    while let Some(chunk) = data.next().await {
        let chunk = chunk?;
        file.write_all(&chunk)
            .await
            .map_err(|e| EnvError::io(EnvOp::Write, Some(path), e))?;
        bytes = bytes.saturating_add(chunk.len() as u64);
    }
    file.flush()
        .await
        .map_err(|e| EnvError::io(EnvOp::Write, Some(path), e))?;
    let file = file.into_std().await;
    match blocking(move || write.commit(&file)).await {
        Ok(()) => Ok(bytes),
        Err(HostError::Io(e)) => Err(EnvError::io(EnvOp::Write, Some(path), e)),
        Err(HostError::Link) => Err(EnvError::new(
            EnvOp::Write,
            Some(path),
            EnvErrorKind::SymlinkLoop,
            "a symbolic link appeared",
        )),
    }
}

/// Runs a host-path call off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, HostError> + Send + 'static,
) -> Result<T, HostError> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|join| Err(HostError::Io(std::io::Error::other(join.to_string()))))
}

/// The engine's options that set `command`'s variables in the container: `-e NAME` for each,
/// the value taken from the engine's environment, as Podman and Docker do for a name without a
/// value.
fn env_options(command: &CommandSpec) -> Result<Vec<OsString>, EnvError> {
    let mut options = Vec::new();
    for name in posix::variable_names(command)? {
        options.push(OsString::from("-e"));
        options.push(OsString::from(name));
    }
    Ok(options)
}

fn local_stdio(spec: StdioSpec) -> std::process::Stdio {
    match spec {
        StdioSpec::Null => std::process::Stdio::null(),
        StdioSpec::Piped => std::process::Stdio::piped(),
        StdioSpec::Inherit => std::process::Stdio::inherit(),
    }
}

/// A process in a container, run by the engine's local process.
#[derive(Debug)]
struct ContainerChild {
    child: tokio::process::Child,
    /// The program's id in the container, until it has exited or been killed: an id used
    /// after that could name another process (review M7 H-4).
    pid: Option<u32>,
    /// The engine's process was waited for.
    exited: bool,
    engine: PathBuf,
    /// The container's id.
    target: String,
    /// The user the program runs as, who may signal it.
    user: Option<String>,
    children: Arc<AtomicUsize>,
}

impl ContainerChild {
    /// `exec [-u user] -- id kill -s KILL pid`.
    fn kill_args(&self, pid: u32) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec!["exec".into()];
        if let Some(user) = &self.user {
            args.push("-u".into());
            args.push(user.into());
        }
        args.extend(
            ["--", self.target.as_str(), "kill", "-s", "KILL"]
                .into_iter()
                .map(OsString::from),
        );
        args.push(pid.to_string().into());
        args
    }
}

/// Kills a program in a container by its id, with the engine's `exec`.
async fn kill_in_container(engine: PathBuf, args: Vec<OsString>) {
    let run = tokio::process::Command::new(engine)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    let _ = tokio::time::timeout(Duration::from_secs(5), run).await;
}

impl Drop for ContainerChild {
    fn drop(&mut self) {
        self.children.fetch_sub(1, Ordering::AcqRel);
        // Dropped while it runs (its task was cancelled): killing the engine's process, which
        // `kill_on_drop` does, leaves the program running in the container, so it is killed
        // there too, as a local child is (review M7 H-4).
        if !self.exited
            && let Some(pid) = self.pid.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let args = self.kill_args(pid);
            runtime.spawn(kill_in_container(self.engine.clone(), args));
        }
    }
}

impl ChildControl for ContainerChild {
    fn wait(&mut self) -> BoxFuture<'_, Result<ProcessStatus, EnvError>> {
        async move {
            use std::os::unix::process::ExitStatusExt;
            let status = self
                .child
                .wait()
                .await
                .map_err(|e| EnvError::io(EnvOp::Process, None, e))?;
            // The engine's `exec` ends with the program.
            self.exited = true;
            self.pid = None;
            Ok(ProcessStatus {
                code: status.code(),
                signal: status.signal(),
            })
        }
        .boxed()
    }

    fn kill(&mut self) -> BoxFuture<'_, Result<(), EnvError>> {
        async move {
            if let Some(pid) = self.pid.take() {
                // Killing the engine's process leaves the program running in the container.
                kill_in_container(self.engine.clone(), self.kill_args(pid)).await;
            }
            let _ = self.child.kill().await;
            self.exited = true;
            Ok(())
        }
        .boxed()
    }

    fn id(&self) -> Option<u32> {
        self.pid
    }
}

impl Environment for ContainerEnv {
    fn id(&self) -> EnvId {
        self.id.clone()
    }

    fn read_stream<'a>(&'a self, path: &'a EnvPath) -> BoxFuture<'a, Result<ByteStream, EnvError>> {
        async move {
            let inspected = self.inspected().await?;
            if let Some((beneath, _)) = Self::host_path(&inspected, path) {
                match blocking(move || hostpath::open_read(&beneath)).await {
                    Ok(file) => {
                        let owned = path.clone();
                        let stream = ReaderStream::with_capacity(
                            tokio::fs::File::from_std(file),
                            READ_CHUNK,
                        )
                        .map(move |chunk| {
                            chunk.map_err(|e| EnvError::io(EnvOp::Read, Some(&owned), e))
                        });
                        return Ok(stream.boxed());
                    }
                    Err(HostError::Io(e)) => return Err(EnvError::io(EnvOp::Read, Some(path), e)),
                    Err(HostError::Link) => {}
                }
            }
            self.read_inside(path).await
        }
        .boxed()
    }

    fn stat<'a>(&'a self, path: &'a EnvPath) -> BoxFuture<'a, Result<FileStat, EnvError>> {
        self.stat_file(path).boxed()
    }

    fn read_dir<'a>(&'a self, path: &'a EnvPath) -> BoxFuture<'a, Result<Vec<DirEntry>, EnvError>> {
        async move {
            let inspected = self.inspected().await?;
            if let Some((beneath, _)) = Self::host_path(&inspected, path) {
                match blocking(move || hostpath::list(&beneath)).await {
                    Ok(entries) => {
                        return Ok(entries
                            .into_iter()
                            .filter(|e| std::str::from_utf8(&e.name).is_ok())
                            .collect());
                    }
                    Err(HostError::Io(e)) => {
                        return Err(EnvError::io(EnvOp::ListDir, Some(path), e));
                    }
                    Err(HostError::Link) => {}
                }
            }
            let out = self
                .checked(EnvOp::ListDir, path, LIST, &[text(EnvOp::ListDir, path)?])
                .await?;
            Ok(parse_list(&out))
        }
        .boxed()
    }

    fn create_dir<'a>(&'a self, path: &'a EnvPath) -> BoxFuture<'a, Result<(), EnvError>> {
        async move {
            if let Some(done) = self
                .host_change(EnvOp::CreateDir, path, None, |at, _| {
                    hostpath::create_dir(at)
                })
                .await
            {
                return done;
            }
            self.checked(
                EnvOp::CreateDir,
                path,
                MKDIR,
                &[text(EnvOp::CreateDir, path)?],
            )
            .await
            .map(drop)
        }
        .boxed()
    }

    fn rename<'a>(
        &'a self,
        from: &'a EnvPath,
        to: &'a EnvPath,
    ) -> BoxFuture<'a, Result<(), EnvError>> {
        async move {
            if let Some(done) = self
                .host_change(EnvOp::Rename, from, Some(to), |at, other| match other {
                    Some(other) => hostpath::rename(at, other),
                    None => Err(HostError::Link),
                })
                .await
            {
                return done;
            }
            let args = [text(EnvOp::Rename, from)?, text(EnvOp::Rename, to)?];
            self.checked(EnvOp::Rename, from, RENAME, &args)
                .await
                .map(drop)
        }
        .boxed()
    }

    fn remove<'a>(
        &'a self,
        path: &'a EnvPath,
        kind: RemoveKind,
    ) -> BoxFuture<'a, Result<(), EnvError>> {
        async move {
            if let Some(done) = self
                .host_change(EnvOp::Remove, path, None, move |at, _| {
                    hostpath::remove(at, kind)
                })
                .await
            {
                return done;
            }
            let script = match kind {
                RemoveKind::File => REMOVE_FILE,
                RemoveKind::EmptyDir => REMOVE_DIR,
                RemoveKind::Tree => REMOVE_TREE,
            };
            self.checked(EnvOp::Remove, path, script, &[text(EnvOp::Remove, path)?])
                .await
                .map(drop)
        }
        .boxed()
    }

    fn write_stream<'a>(
        &'a self,
        path: &'a EnvPath,
        data: ByteStream,
        options: &'a WriteOptions,
    ) -> BoxFuture<'a, Result<WriteReport, EnvError>> {
        self.write(path, data, options).boxed()
    }

    fn canonicalize<'a>(&'a self, path: &'a EnvPath) -> BoxFuture<'a, Result<EnvPath, EnvError>> {
        self.canonical(EnvOp::Canonicalize, path).boxed()
    }

    fn spawn<'a>(&'a self, command: &'a CommandSpec) -> BoxFuture<'a, Result<Child, EnvError>> {
        self.spawn_process(command).boxed()
    }

    fn connect(&self) -> BoxFuture<'_, Result<EnvInfo, EnvError>> {
        async move { Ok(self.inspected().await?.info.clone()) }.boxed()
    }

    fn disconnect(&self) -> BoxFuture<'_, ()> {
        async move {
            let had = self.state.lock().await.take().is_some();
            self.connected.store(false, Ordering::Release);
            if had {
                self.report(EnvState::Disconnected {
                    reason: "closed".to_owned(),
                });
            }
        }
        .boxed()
    }

    fn agent_host_facts<'a>(
        &'a self,
        _local: &'a LocalDirs,
    ) -> BoxFuture<'a, Result<HostFacts, EnvError>> {
        self.host_facts().boxed()
    }

    fn idle_for(&self, now: Instant) -> Option<Duration> {
        if !self.connected.load(Ordering::Acquire) || self.children.load(Ordering::Acquire) > 0 {
            return None;
        }
        let last = *self.last.lock().unwrap_or_else(PoisonError::into_inner);
        Some(now.saturating_duration_since(last))
    }

    fn terminal_command(&self, command: &CommandSpec) -> Result<CommandSpec, EnvError> {
        // The id and user known from inspecting, if it has happened; the name and the
        // container's own user otherwise.
        let known = self.state.try_lock().ok().and_then(|state| {
            state
                .as_ref()
                .map(|inspected| (inspected.id.clone(), inspected.user.clone()))
        });
        let (target, user) = match known {
            Some((id, user)) => (id, user.or_else(|| self.options.user.clone())),
            None => (self.name.as_str().to_owned(), self.options.user.clone()),
        };
        let mut args = Self::exec_prefix(&target, true, true, user.as_deref());
        let at = args.len().saturating_sub(2);
        args.splice(at..at, env_options(command)?);
        args.extend(
            posix::terminal_wrapped_inheriting(command)?
                .into_iter()
                .map(OsString::from),
        );
        let mut spec = CommandSpec::new(self.options.engine.as_os_str())
            .args(args)
            .stdin(StdioSpec::Inherit)
            .stdout(StdioSpec::Inherit)
            .stderr(StdioSpec::Inherit);
        // The engine's own environment carries the values to `-e NAME`.
        for (key, value) in command.env_vars() {
            spec = spec.env(key.clone(), value.clone());
        }
        Ok(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A container id as the engines write it.
    const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    const INSPECT: &str = r#"[{
        "Id": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "State": {"Running": true},
        "Config": {
            "User": "root",
            "WorkingDir": "/",
            "Env": ["PATH=/usr/bin", "HOME=/root"],
            "Labels": {
                "devcontainer.local_folder": "/home/u/p",
                "devcontainer.metadata": "[{\"remoteUser\":\"root\"},{\"remoteUser\":\"vscode\"}]"
            }
        },
        "Mounts": [
            {"Type": "volume", "Name": "v", "Source": "v", "Destination": "/data", "RW": true},
            {"Type": "bind", "Source": "/home/u/p", "Destination": "/workspaces/p", "RW": true},
            {"Type": "bind", "Source": "/home/u/p/sub", "Destination": "/workspaces/p/sub", "RW": false}
        ]
    }]"#;

    #[test]
    fn inspect_gives_bind_mounts_the_remote_user_and_home() {
        let inspected = parse_inspect(INSPECT).expect("parses");
        assert_eq!(inspected.mounts.len(), 2);
        assert_eq!(
            inspected.mounts.first().map(|m| m.destination.to_string()),
            Some("/workspaces/p/sub".to_owned()),
            "the inner mount comes first"
        );
        assert_eq!(inspected.user.as_deref(), Some("vscode"));
        assert_eq!(
            inspected.info.home.map(|h| h.to_string()),
            Some("/root".to_owned())
        );
    }

    #[test]
    fn a_stopped_container_is_refused() {
        let stopped = INSPECT.replace("\"Running\": true", "\"Running\": false");
        assert!(parse_inspect(&stopped).is_err());
        assert!(parse_inspect("[]").is_err());
    }

    #[test]
    fn host_paths_are_found_only_inside_bind_mounts() {
        let inspected = parse_inspect(INSPECT).expect("parses");
        let path = |p: &str| EnvPath::new(p).expect("path");
        let found = ContainerEnv::host_path(&inspected, &path("/workspaces/p/src/a.rs"));
        assert_eq!(
            found,
            Beneath::new(std::path::Path::new("/home/u/p"), b"/src/a.rs").map(|b| (b, true))
        );
        let inner = ContainerEnv::host_path(&inspected, &path("/workspaces/p/sub/x"));
        assert_eq!(inner.map(|(_, rw)| rw), Some(false));
        assert!(ContainerEnv::host_path(&inspected, &path("/workspaces/pother/x")).is_none());
        assert!(ContainerEnv::host_path(&inspected, &path("/etc/passwd")).is_none());
        assert!(ContainerEnv::host_path(&inspected, &path("/workspaces/p/../../etc")).is_none());
    }

    #[test]
    fn a_file_mounted_on_its_own_inside_a_mounted_folder_is_left_to_the_container() {
        // Review M7 H-1: the folder's own file at that place, which the container does not
        // see, would be read and written.
        let json = r#"[{"Id": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "State": {"Running": true}, "Config": {}, "Mounts": [
            {"Type": "bind", "Source": "/home/u/w", "Destination": "/work", "RW": true},
            {"Type": "bind", "Source": "/home/u/x", "Destination": "/work/x", "RW": true}]}]"#;
        let mut inspected = parse_inspect(json).expect("parses");
        // Verification keeps the folder only.
        inspected
            .mounts
            .retain(|m| m.destination.as_bytes() == b"/work");
        let path = |p: &str| EnvPath::new(p).expect("path");
        assert!(ContainerEnv::host_path(&inspected, &path("/work/x")).is_none());
        assert!(ContainerEnv::host_path(&inspected, &path("/work/x/y")).is_none());
        assert!(ContainerEnv::host_path(&inspected, &path("/work/xy")).is_some());
        assert!(ContainerEnv::host_path(&inspected, &path("/work")).is_some());
    }

    #[test]
    fn the_core_maps_files_through_the_verified_mounts_as_host_paths_do() {
        // Plan agent-protection §5.10: the core's mapping and `host_path` follow one rule.
        let json = r#"[{"Id": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "State": {"Running": true}, "Config": {}, "HostsPath": "/run/hosts", "Mounts": [
            {"Type": "bind", "Source": "/home/u/w", "Destination": "/work", "RW": true},
            {"Type": "bind", "Source": "/home/u/x", "Destination": "/work/x", "RW": true}]}]"#;
        let mut inspected = parse_inspect(json).expect("parses");
        inspected
            .mounts
            .retain(|m| m.destination.as_bytes() == b"/work");
        share_mounts(&mut inspected);
        let path = |p: &str| EnvPath::new(p).expect("path");
        assert_eq!(
            inspected.info.mounts,
            [MountMap {
                local: path("/home/u/w"),
                container: path("/work"),
            }]
        );
        for p in [
            "/work",
            "/work/a.rs",
            "/work/x",
            "/work/x/y",
            "/work/xy",
            "/etc/hosts",
            "/w",
        ] {
            let host = ContainerEnv::host_path(&inspected, &path(p)).map(|(beneath, _)| beneath);
            let core = inspected.info.local_path(&path(p)).map(|local| {
                let rest = local
                    .as_bytes()
                    .strip_prefix(b"/home/u/w")
                    .expect("in the mount");
                Beneath::new(std::path::Path::new("/home/u/w"), rest).expect("a path")
            });
            assert_eq!(core, host, "{p}");
        }
    }

    #[test]
    fn ls_modes_become_permission_bits() {
        assert_eq!(parse_mode("-rw-r--r--"), Some(0o644));
        assert_eq!(parse_mode("drwxr-xr-x"), Some(0o755));
        assert_eq!(parse_mode("-rwsr-sr-t"), Some(0o7755));
        assert_eq!(parse_mode("-rwSr-Sr-T"), Some(0o7644));
        assert_eq!(parse_mode("-rw-------."), Some(0o600));
        assert_eq!(parse_mode("short"), None);
    }

    #[test]
    fn stat_output_gives_kind_size_links_and_access() {
        let out = "f r\n-rw-r--r--    2 1000     1000          1234 Jan  1 00:00 /x\n";
        let (stat, links) = parse_stat(out).expect("parses");
        assert_eq!(
            (stat.kind, stat.size, stat.mode, links),
            (FileKind::File, 1234, 0o644, 2)
        );
        assert!(stat.read_only);
        assert_eq!(stat.modified, None);
    }

    #[test]
    fn listings_are_split_at_nul_bytes() {
        let listed = parse_list(b"fa b\0dsub\0llink\0f\xff\0");
        let names: Vec<_> = listed.iter().map(|e| (e.name.clone(), e.kind)).collect();
        assert_eq!(
            names,
            [
                (b"a b".to_vec(), FileKind::File),
                (b"sub".to_vec(), FileKind::Directory),
                (b"link".to_vec(), FileKind::Symlink),
            ]
        );
    }

    #[test]
    fn script_failures_keep_their_kind() {
        let path = EnvPath::new("/x").expect("path");
        assert_eq!(
            script_error(EnvOp::Read, &path, Some(3), "").kind(),
            EnvErrorKind::NotFound
        );
        assert_eq!(
            script_error(
                EnvOp::Write,
                &path,
                Some(1),
                "sh: can't create /x: Permission denied"
            )
            .kind(),
            EnvErrorKind::PermissionDenied
        );
        assert_eq!(
            script_error(
                EnvOp::Write,
                &path,
                Some(2),
                "cat: /x: Too many levels of symbolic links"
            )
            .kind(),
            EnvErrorKind::SymlinkLoop
        );
    }

    #[tokio::test]
    async fn the_posix_scripts_work_in_a_plain_shell() {
        // The scripts run here with the system's `sh`, as the container would run them.
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let run = |script: &'static str, args: Vec<String>| async move {
            let out = tokio::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .arg("sh")
                .args(args)
                .output()
                .await
                .expect("runs");
            (out.status.code(), out.stdout)
        };
        let p = |name: &str| root.join(name).to_string_lossy().into_owned();
        assert_eq!(run(MKDIR, vec![p("d")]).await.0, Some(0));
        assert_eq!(run(MKDIR, vec![p("d")]).await.0, Some(EXISTS));
        assert_eq!(run(MKDIR, vec![p("missing/d")]).await.0, Some(NOT_FOUND));
        std::fs::write(root.join("d/f"), "hello").expect("write");
        std::fs::write(root.join("d/.hidden"), "").expect("write");
        let (code, out) = run(LIST, vec![p("d")]).await;
        assert_eq!(code, Some(0));
        let mut names: Vec<_> = parse_list(&out).into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, [b".hidden".to_vec(), b"f".to_vec()]);
        let (code, out) = run(STAT, vec![p("d/f")]).await;
        assert_eq!(code, Some(0));
        let (stat, links) = parse_stat(&String::from_utf8_lossy(&out)).expect("parses");
        assert_eq!((stat.kind, stat.size, links), (FileKind::File, 5, 1));
        assert_eq!(run(STAT, vec![p("nothing")]).await.0, Some(NOT_FOUND));
        assert_eq!(run(READ, vec![p("d")]).await.0, Some(IS_A_DIRECTORY));
        assert_eq!(run(READ, vec![p("d/f")]).await.1, b"hello");
        let (code, out) = run(CANONICAL, vec![format!("{}/d/../d/f", root.display())]).await;
        assert_eq!(code, Some(0));
        assert_eq!(String::from_utf8_lossy(&out).trim_end(), p("d/f"));
        assert_eq!(
            run(REMOVE_DIR, vec![p("d")]).await.0.map(|c| c != 0),
            Some(true)
        );
        assert_eq!(run(REMOVE_TREE, vec![p("d")]).await.0, Some(0));
        assert_eq!(run(REMOVE_FILE, vec![p("d")]).await.0, Some(NOT_FOUND));
    }

    /// A container engine that runs `exec` on this machine, for a container `fake` with no
    /// bind mounts, so that the paths of the tests' temporary files are "inside" it.
    fn fake_engine(dir: &std::path::Path) -> PathBuf {
        fake_engine_inspecting(
            dir,
            &format!(
                r#"[{{"Id":"{ID}","State":{{"Running":true}},"Config":{{"WorkingDir":"/"}},"Mounts":[],"HostConfig":{{}}}}]"#
            ),
        )
    }

    /// A fake engine whose `inspect` prints `json`.
    fn fake_engine_inspecting(dir: &std::path::Path, json: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(dir.join("inspect.json"), json).expect("write the inspect output");
        let engine = dir.join("engine");
        // `volume inspect` prints `volume.json`; a container id written to `gone` is one the
        // engine no longer knows, as after the container was made again.
        let script = r#"#!/bin/sh
here="$(dirname -- "$0")"
case "$1" in
inspect)
  for last; do :; done
  if [ -f "$here/gone" ] && [ "$last" = "$(cat "$here/gone")" ]; then
    echo "Error: no container with name or ID \"$last\" found: no such container" >&2
    exit 125
  fi
  cat "$here/inspect.json" ;;
volume) cat "$here/volume.json" ;;
exec)
  shift
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do
    case "$1" in -u|-w|-e) shift ;; esac
    shift
  done
  if [ -f "$here/gone" ] && [ "$2" = "$(cat "$here/gone")" ]; then
    echo "Error: no container with name or ID \"$2\" found: no such container" >&2
    exit 125
  fi
  shift 2
  exec "$@" ;;
*) exit 1 ;;
esac
"#;
        std::fs::write(&engine, script).expect("write the engine");
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755))
            .expect("make it executable");
        engine
    }

    /// [`fake_engine`], which also writes its arguments, one to a line, to `args`.
    fn recording_engine(dir: &std::path::Path) -> PathBuf {
        let engine = fake_engine(dir);
        let script = std::fs::read_to_string(&engine).expect("read the engine");
        let script = script.replacen(
            "#!/bin/sh\n",
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$(dirname -- \"$0\")/args\"\n",
            1,
        );
        std::fs::write(&engine, script).expect("write the engine");
        engine
    }

    fn fake_env(engine: PathBuf) -> ContainerEnv {
        ContainerEnv::new(
            ContainerName::new("fake").expect("a valid name"),
            ContainerOptions {
                engine,
                ..ContainerOptions::default()
            },
        )
    }

    #[tokio::test]
    async fn variables_reach_the_process_without_their_values_on_a_command_line() {
        // Review M8 H-5: `NAME=VALUE` went on the engine's command line, which every user of
        // the machine can read, for as long as an agent ran.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let env = fake_env(recording_engine(dir.path()));
        let spec = CommandSpec::new("sh")
            .arg("-c")
            .arg(r#"printf '%s' "$GURU_TEST_KEY""#)
            .env("GURU_TEST_KEY", "s3cret value")
            .stdout(StdioSpec::Piped);
        let mut child = env.spawn_process(&spec).await.expect("it starts");
        let mut out = String::new();
        let mut stdout = child.take_stdout().expect("its output");
        tokio::time::timeout(Duration::from_secs(30), stdout.read_to_string(&mut out))
            .await
            .expect("it ends in time")
            .expect("it reads");
        assert_eq!(out, "s3cret value");
        let args = std::fs::read_to_string(dir.path().join("args")).expect("the arguments");
        assert!(args.lines().any(|a| a == "GURU_TEST_KEY"), "{args}");
        assert!(!args.contains("s3cret"), "{args}");
        let terminal = env.terminal_command(&spec).expect("a command");
        let words: Vec<String> = terminal
            .arguments()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(words.iter().any(|w| w == "GURU_TEST_KEY"), "{words:?}");
        assert!(words.iter().all(|w| !w.contains("s3cret")), "{words:?}");
        assert!(
            terminal
                .env_vars()
                .iter()
                .any(|(k, v)| k == "GURU_TEST_KEY" && v == "s3cret value")
        );
    }

    #[tokio::test]
    async fn an_empty_variable_reaches_the_process_set_and_empty() {
        // Plan more-agents D6: the gateway's `ANTHROPIC_API_KEY` is set to the empty string,
        // which the engine passes with `-e NAME` as set, not unset.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let env = fake_env(recording_engine(dir.path()));
        let spec = CommandSpec::new("sh")
            .arg("-c")
            .arg(r#"printf '%s' "${GURU_TEST_EMPTY+set}""#)
            .env("GURU_TEST_EMPTY", "")
            .stdout(StdioSpec::Piped);
        let mut child = env.spawn_process(&spec).await.expect("it starts");
        let mut out = String::new();
        let mut stdout = child.take_stdout().expect("its output");
        tokio::time::timeout(Duration::from_secs(30), stdout.read_to_string(&mut out))
            .await
            .expect("it ends in time")
            .expect("it reads");
        assert_eq!(out, "set");
        let args = std::fs::read_to_string(dir.path().join("args")).expect("the arguments");
        assert!(args.lines().any(|a| a == "GURU_TEST_EMPTY"), "{args}");
    }

    #[tokio::test]
    async fn a_file_inside_longer_than_the_output_limit_streams() {
        // Review M7 H-5: the read stopped at 16 MiB, and waited a minute for the engine.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let env = fake_env(fake_engine(dir.path()));
        let big = dir.path().join("big");
        let size = usize::try_from(OUTPUT_LIMIT).expect("small") + 3 * READ_CHUNK + 7;
        std::fs::write(&big, vec![b'x'; size]).expect("write");
        let path = EnvPath::from_local(&big).expect("an absolute path");
        let read = tokio::time::timeout(Duration::from_secs(30), async {
            let mut stream = env.read_stream(&path).await.expect("the read starts");
            let (mut total, mut pieces) = (0, 0);
            while let Some(piece) = stream.next().await {
                total += piece.expect("a piece").len();
                pieces += 1;
            }
            (total, pieces)
        })
        .await
        .expect("the read ends in time");
        assert_eq!(read.0, size);
        assert!(read.1 > 1, "the file comes in pieces");
    }

    #[tokio::test]
    async fn reading_inside_a_missing_file_or_a_directory_fails_at_once() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let env = fake_env(fake_engine(dir.path()));
        let missing = EnvPath::from_local(&dir.path().join("missing")).expect("a path");
        let error = env.read_stream(&missing).await.err().expect("an error");
        assert_eq!(error.kind(), EnvErrorKind::NotFound);
        let folder = EnvPath::from_local(dir.path()).expect("a path");
        let error = env.read_stream(&folder).await.err().expect("an error");
        assert_eq!(error.kind(), EnvErrorKind::IsADirectory);
        let empty = dir.path().join("empty");
        std::fs::write(&empty, "").expect("write");
        let empty = EnvPath::from_local(&empty).expect("a path");
        let mut stream = env.read_stream(&empty).await.expect("the read starts");
        assert!(stream.next().await.is_none());
    }

    #[tokio::test]
    async fn a_tool_with_much_error_output_never_waits_on_a_full_pipe() {
        // Review M7 H-5: standard output was read to its end before standard error, so a tool
        // that filled the error pipe waited for the timeout.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let env = fake_env(fake_engine(dir.path()));
        let args: Vec<OsString> = [
            "exec",
            "--",
            "fake",
            "sh",
            "-c",
            "i=0; while [ $i -lt 4000 ]; do echo 'a line of error output' >&2; i=$((i+1)); done; echo done",
        ]
        .map(OsString::from)
        .to_vec();
        let out = tokio::time::timeout(Duration::from_secs(30), env.engine(&args, None))
            .await
            .expect("the tool ends in time")
            .expect("it runs");
        assert_eq!(out.stdout, b"done\n");
        let too_long: Vec<OsString> = [
            "exec",
            "--",
            "fake",
            "head",
            "-c",
            &(OUTPUT_LIMIT + 1).to_string(),
            "/dev/zero",
        ]
        .map(OsString::from)
        .to_vec();
        let error = tokio::time::timeout(Duration::from_secs(30), env.engine(&too_long, None))
            .await
            .expect("the tool ends in time")
            .err()
            .expect("too much output fails");
        assert!(error.to_string().contains("longer than 16 MiB"), "{error}");
    }

    #[tokio::test]
    async fn a_mount_the_container_does_not_see_here_is_not_used() {
        // Review M7 H-1: a remote engine's mount source, which names a folder that happens to
        // exist here, was read and written here. The fake container's process is guru's own,
        // in guru's mount namespace, so its mounts cannot be verified; reads and writes go
        // through the engine, which here runs its commands on this machine at the
        // destination.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let source = dir.path().join("source");
        let destination = dir.path().join("destination");
        std::fs::create_dir(&source).expect("mkdir");
        std::fs::create_dir(&destination).expect("mkdir");
        std::fs::write(source.join("f"), "the wrong machine's").expect("write");
        std::fs::write(destination.join("f"), "the container's").expect("write");
        let json = serde_json::json!([{
            "Id": ID,
            "State": {"Running": true, "Pid": std::process::id()},
            "Config": {"WorkingDir": "/"},
            "Mounts": [{
                "Type": "bind",
                "Source": source.to_string_lossy(),
                "Destination": destination.to_string_lossy(),
                "RW": true,
            }],
        }]);
        let env = fake_env(fake_engine_inspecting(dir.path(), &json.to_string()));
        let file = EnvPath::from_local(&destination.join("f")).expect("a path");
        let read = env.read_stream(&file).await.expect("reads");
        let read: Vec<u8> = read
            .map(|piece| piece.expect("a piece").to_vec())
            .concat()
            .await;
        assert_eq!(read, b"the container's");
        let inspected = env.inspected().await.expect("inspected");
        assert!(inspected.mounts.is_empty(), "{:?}", inspected.mounts);
        assert!(!inspected.host_writes);
        // The core maps no file through a mount that is not verified (plan agent-protection
        // §5.10), but knows what is mounted.
        let info = env.connect().await.expect("connects");
        assert!(info.mounts.is_empty());
        assert_eq!(
            info.mount_points,
            [EnvPath::from_local(&destination).expect("a path")]
        );
        let new = EnvPath::from_local(&destination.join("new")).expect("a path");
        env.write_stream(
            &new,
            futures::stream::once(async { Ok(Bytes::from_static(b"x")) }).boxed(),
            &WriteOptions::default(),
        )
        .await
        .expect("writes");
        assert!(destination.join("new").exists());
        assert!(!source.join("new").exists());
    }

    #[tokio::test]
    async fn a_file_mounted_on_its_own_is_written_in_place() {
        // Review M7 H-1: a file mounted on its own (`-v ./file:/app/file`, and the engine's
        // `/etc/hosts`) cannot be renamed over, so the container writes it in place.
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("a temporary directory");
        // The mount's destination is the canonical path the write resolves to, in case the
        // temporary directory is reached through a symbolic link.
        let root = dir.path().canonicalize().expect("canonical");
        let mounted = root.join("settings");
        let backups = root.join("backups");
        std::fs::write(&mounted, "old").expect("write");
        std::fs::create_dir(&backups).expect("mkdir");
        let json = serde_json::json!([{
            "Id": ID,
            "State": {"Running": true, "Pid": std::process::id()},
            "Config": {"WorkingDir": "/"},
            "HostsPath": "/run/engine/hosts",
            "ResolvConfPath": "",
            "Mounts": [{
                "Type": "bind",
                "Source": "/elsewhere/settings",
                "Destination": mounted.to_string_lossy(),
                "RW": true,
            }],
        }]);
        let env = fake_env(fake_engine_inspecting(dir.path(), &json.to_string()));
        let inspected = env.inspected().await.expect("inspected");
        let at = |p: &str| EnvPath::new(p).expect("a path");
        assert!(inspected.mount_points.contains(&at("/etc/hosts")));
        assert!(!inspected.mount_points.contains(&at("/etc/resolv.conf")));
        assert!(!inspected.mount_points.contains(&at("/etc/hostname")));
        let inode = std::fs::metadata(&mounted).expect("stat").ino();
        let report = env
            .write_stream(
                &EnvPath::from_local(&mounted).expect("a path"),
                futures::stream::once(async { Ok(Bytes::from_static(b"new")) }).boxed(),
                &WriteOptions {
                    backup_dir: Some(EnvPath::from_local(&backups).expect("a path")),
                },
            )
            .await
            .expect("writes");
        assert_eq!(report.method, WriteMethod::InPlace);
        assert_eq!(std::fs::read_to_string(&mounted).expect("read"), "new");
        assert_eq!(std::fs::metadata(&mounted).expect("stat").ino(), inode);
    }

    // ---------------------------------------------------------------------------------------
    // Plan agent-protection: the container's id, labels, mounts, and isolation.
    // ---------------------------------------------------------------------------------------

    /// `INSPECT` with `HostConfig` set to `host_config`, a JSON value.
    fn inspect_with_host_config(host_config: &str) -> String {
        INSPECT.replacen(
            r#""Mounts": ["#,
            &format!(r#""HostConfig": {host_config}, "Mounts": ["#),
            1,
        )
    }

    #[test]
    fn inspect_needs_a_container_id_of_64_hex_digits() {
        let inspected = parse_inspect(INSPECT).expect("parses");
        assert_eq!(inspected.id, ID);
        let error = EngineProblem::Id.to_string();
        for bad in [
            "",
            "abc",
            &ID.to_uppercase(),
            &format!("{ID}0"),
            &"g".repeat(64),
        ] {
            let json = INSPECT.replacen(ID, bad, 1);
            assert_eq!(parse_inspect(&json), Err(error.clone()), "{bad:?}");
        }
        let missing = INSPECT.replacen(&format!(r#""Id": "{ID}","#), "", 1);
        assert_eq!(parse_inspect(&missing), Err(error));
    }

    #[test]
    fn the_cli_s_labels_make_a_devcontainer_and_name_its_folder() {
        let inspected = parse_inspect(INSPECT).expect("parses");
        assert!(inspected.devcontainer);
        assert_eq!(inspected.local_folder, Some(PathBuf::from("/home/u/p")));
        let config_file = INSPECT.replacen(
            r#""devcontainer.local_folder": "/home/u/p""#,
            r#""devcontainer.config_file": "/home/u/p/.devcontainer/devcontainer.json""#,
            1,
        );
        let inspected = parse_inspect(&config_file).expect("parses");
        assert!(inspected.devcontainer);
        assert_eq!(inspected.local_folder, None);
        // The image's metadata label alone is inherited by every container made from it.
        let metadata_only = INSPECT.replacen(r#""devcontainer.local_folder": "/home/u/p","#, "", 1);
        assert!(!parse_inspect(&metadata_only).expect("parses").devcontainer);
        let relative = INSPECT.replacen("\"/home/u/p\",", "\"p\",", 1);
        assert_eq!(parse_inspect(&relative).expect("parses").local_folder, None);
    }

    #[test]
    fn every_bind_mount_and_volume_is_declared_before_verification() {
        let mut inspected = parse_inspect(INSPECT).expect("parses");
        let at = |p: &str| EnvPath::new(p).expect("a path");
        let declared = vec![
            Declared::Volume {
                name: "v".into(),
                destination: at("/data"),
                writable: true,
            },
            Declared::Bind {
                source: PathBuf::from("/home/u/p"),
                destination: at("/workspaces/p"),
                writable: true,
            },
            Declared::Bind {
                source: PathBuf::from("/home/u/p/sub"),
                destination: at("/workspaces/p/sub"),
                writable: false,
            },
        ];
        assert_eq!(inspected.declared, Ok(declared.clone()));
        // Verification drops mounts for file access, never from the declared list.
        inspected = verify_mounts(inspected, None, 0);
        assert!(inspected.mounts.is_empty());
        assert_eq!(inspected.declared, Ok(declared));
    }

    #[test]
    fn unreadable_mounts_fail_the_host_check_closed() {
        let mounts = |list: &str| {
            let json = format!(
                r#"[{{"Id": "{ID}", "State": {{"Running": true}}, "Config": {{}}, "Mounts": {list}}}]"#
            );
            parse_inspect(&json).expect("parses").declared
        };
        assert_eq!(mounts("null"), Ok(Vec::new()));
        assert_eq!(mounts("[]"), Ok(Vec::new()));
        assert_eq!(
            mounts(r#"[{"Type": "tmpfs", "Destination": "/tmp"}]"#),
            Ok(Vec::new())
        );
        for bad in [
            "{}",
            r#""x""#,
            r#"[{"Type": "bind", "Destination": "/x"}]"#,
            r#"[{"Type": "bind", "Source": "rel", "Destination": "/x"}]"#,
            r#"[{"Type": "bind", "Source": "/x"}]"#,
            r#"[{"Type": "volume", "Destination": "/x"}]"#,
            r#"[{"Source": "/x", "Destination": "/x"}]"#,
        ] {
            assert_eq!(mounts(bad), Err(EngineProblem::Mounts), "{bad}");
        }
        let json = format!(r#"[{{"Id": "{ID}", "State": {{"Running": true}}, "Config": {{}}}}]"#);
        let inspected = parse_inspect(&json).expect("ordinary file access still works");
        assert_eq!(inspected.declared, Err(EngineProblem::Mounts));
    }

    #[test]
    fn host_config_settings_that_weaken_isolation_are_read() {
        let isolation = |config: &str| {
            parse_inspect(&inspect_with_host_config(config))
                .expect("parses")
                .isolation
        };
        assert_eq!(isolation("{}"), Ok(Isolation::default()));
        let all = isolation(
            r#"{"Privileged": true, "PidMode": "host", "NetworkMode": "ns:/proc/1/ns/net",
                "IpcMode": "host", "CgroupnsMode": "host", "Devices": [{"PathOnHost": "/dev/kvm"}],
                "CapAdd": ["SYS_ADMIN"], "SecurityOpt": ["seccomp=unconfined",
                "apparmor:unconfined", "label=disable", "label:disable", "systempaths=unconfined",
                "unmask=ALL", "no-new-privileges", "label=type:container_t"]}"#,
        )
        .expect("readable");
        assert!(all.privileged);
        assert_eq!(
            all.namespaces,
            vec![Namespace::Pid, Namespace::Network, Namespace::Ipc]
        );
        assert_eq!(
            all.unconfined,
            [
                "seccomp=unconfined",
                "apparmor:unconfined",
                "label=disable",
                "label:disable",
                "systempaths=unconfined",
                "unmask=ALL"
            ]
            .map(str::to_owned)
            .to_vec()
        );
        assert!(all.devices);
        assert_eq!(all.cap_add, vec!["SYS_ADMIN".to_owned()]);
        // Ordinary settings, in both engines' dialects: nothing is found.
        let plain = isolation(
            r#"{"Privileged": false, "PidMode": "", "NetworkMode": "bridge", "IpcMode": "private",
                "Devices": null, "CapAdd": null, "SecurityOpt": null, "CgroupnsMode": "host"}"#,
        );
        assert_eq!(plain, Ok(Isolation::default()));
    }

    #[test]
    fn unreadable_host_config_fails_the_host_check_closed() {
        let problem = Err(EngineProblem::HostConfig);
        let without = parse_inspect(INSPECT).expect("parses");
        assert_eq!(without.isolation, problem, "a missing HostConfig");
        for bad in [
            "null",
            "[]",
            r#""x""#,
            r#"{"Privileged": "yes"}"#,
            r#"{"PidMode": 1}"#,
            r#"{"SecurityOpt": "seccomp=unconfined"}"#,
            r#"{"SecurityOpt": [1]}"#,
            r#"{"Devices": {}}"#,
            r#"{"CapAdd": [true]}"#,
        ] {
            let inspected = parse_inspect(&inspect_with_host_config(bad)).expect("parses");
            assert_eq!(inspected.isolation, problem, "{bad}");
        }
    }

    #[test]
    fn a_local_bind_volume_counts_as_a_bind_mount() {
        assert_eq!(
            parse_volume(
                r#"[{"Name": "v", "Driver": "local",
                     "Options": {"type": "none", "o": "bind", "device": "/home/u"}}]"#
            ),
            Ok(Some(PathBuf::from("/home/u")))
        );
        assert_eq!(
            parse_volume(r#"[{"Driver": "local", "Options": {"o": "rw,rbind", "device": "/x"}}]"#),
            Ok(Some(PathBuf::from("/x")))
        );
        assert_eq!(
            parse_volume(r#"[{"Driver": "local", "Options": {}}]"#),
            Ok(None)
        );
        assert_eq!(
            parse_volume(r#"[{"Driver": "local", "Options": null}]"#),
            Ok(None)
        );
        assert_eq!(
            parse_volume(r#"[{"Driver": "nfs", "Options": {"o": "bind", "device": "/x"}}]"#),
            Ok(None)
        );
        // It binds something, but not a path guru can compare: unreadable.
        assert_eq!(
            parse_volume(r#"[{"Driver": "local", "Options": {"o": "bind", "device": "x"}}]"#),
            Err(EngineProblem::Volume)
        );
        assert_eq!(
            parse_volume(r#"[{"Driver": "local", "Options": {"type": "bind"}}]"#),
            Err(EngineProblem::Volume)
        );
        assert_eq!(parse_volume("[]"), Err(EngineProblem::Volume));
        assert_eq!(parse_volume("not json"), Err(EngineProblem::Volume));
    }

    #[test]
    fn podman_s_bind_volumes_without_o_count_as_bind_mounts() {
        // Review agent-protection H-3: `podman volume create -o type=bind -o device=/home/me`.
        for kind in ["bind", "rbind", " bind "] {
            let json = format!(
                r#"[{{"Name": "v", "Driver": "local",
                     "Options": {{"type": "{kind}", "device": "/home/me"}}}}]"#
            );
            assert_eq!(
                parse_volume(&json),
                Ok(Some(PathBuf::from("/home/me"))),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_volume_of_a_device_or_image_here_counts_as_a_mount_of_it() {
        assert_eq!(
            parse_volume(
                r#"[{"Driver": "local", "Options": {"type": "ext4", "device": "/dev/sda1"}}]"#
            ),
            Ok(Some(PathBuf::from("/dev/sda1")))
        );
        assert_eq!(
            parse_volume(
                r#"[{"Driver": "local",
                     "Options": {"o": "loop", "device": "/home/me/disk.img"}}]"#
            ),
            Ok(Some(PathBuf::from("/home/me/disk.img")))
        );
        // A tmpfs is memory, whatever its device is called.
        assert_eq!(
            parse_volume(
                r#"[{"Driver": "local", "Options": {"type": "tmpfs", "device": "tmpfs"}}]"#
            ),
            Ok(None)
        );
    }

    #[test]
    fn a_volume_of_a_network_share_fails_the_check() {
        for options in [
            r#"{"type": "nfs", "o": "addr=10.0.0.1,rw", "device": ":/export/home"}"#,
            r#"{"type": "nfs", "o": "addr=127.0.0.1", "device": "/export/home"}"#,
            r#"{"type": "cifs", "o": "username=me", "device": "//server/share"}"#,
            r#"{"type": "nfs4", "device": "server:/export"}"#,
        ] {
            let json = format!(r#"[{{"Driver": "local", "Options": {options}}}]"#);
            assert_eq!(
                parse_volume(&json),
                Err(EngineProblem::VolumeShare),
                "{options}"
            );
        }
    }

    #[test]
    fn the_engine_s_lost_container_error_is_recognized() {
        assert!(gone(
            "Error: no container with name or ID \"abc\" found: no such container"
        ));
        assert!(gone("Error response from daemon: No such container: abc"));
        assert!(!gone("Error: permission denied"));
    }

    #[tokio::test]
    async fn every_exec_names_the_container_s_id() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let env = fake_env(recording_engine(dir.path()));
        let file = dir.path().join("f");
        std::fs::write(&file, "x").expect("write");
        env.stat(&EnvPath::from_local(&file).expect("a path"))
            .await
            .expect("stats");
        let args = std::fs::read_to_string(dir.path().join("args")).expect("the arguments");
        let execs = args.split("\nexec\n").skip(1).count();
        assert!(execs >= 2, "the probe and the stat: {args}");
        for exec in args.split("\nexec\n").skip(1) {
            let target = exec.lines().skip_while(|l| *l != "--").nth(1);
            assert_eq!(target, Some(ID), "{exec}");
        }
        // The name is used only to inspect the container.
        let named = args.lines().filter(|line| *line == "fake").count();
        let inspects = args.lines().filter(|line| *line == "inspect").count();
        assert_eq!(named, inspects, "{args}");
        // A terminal's command names the id once the container is known.
        let spec = env
            .terminal_command(&CommandSpec::new("sh"))
            .expect("a command");
        let names: Vec<&std::ffi::OsStr> =
            spec.arguments().iter().map(OsString::as_os_str).collect();
        assert!(names.contains(&std::ffi::OsStr::new(ID)), "{names:?}");
    }

    #[tokio::test]
    async fn a_container_made_again_under_the_same_name_is_inspected_again() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let env = fake_env(fake_engine(dir.path()));
        let file = EnvPath::from_local(&dir.path().join("f")).expect("a path");
        std::fs::write(dir.path().join("f"), "x").expect("write");
        env.stat(&file).await.expect("stats");
        let facts = env.host_facts().await.expect("facts");
        // The container is made again: the old id is gone, and the name has a new one.
        let new_id = "f".repeat(64);
        std::fs::write(dir.path().join("gone"), ID).expect("write");
        let json = std::fs::read_to_string(dir.path().join("inspect.json")).expect("read");
        std::fs::write(dir.path().join("inspect.json"), json.replace(ID, &new_id)).expect("write");
        let error = env
            .stat(&file)
            .await
            .expect_err("the old container is gone");
        assert_eq!(error.kind(), EnvErrorKind::Disconnected);
        // The next use inspects the new container, with new facts.
        env.stat(&file).await.expect("stats in the new container");
        assert_eq!(env.inspected().await.expect("inspected").id, new_id);
        let again = env.host_facts().await.expect("facts");
        assert_ne!(again, facts);
        assert!(matches!(again, HostFacts::Container(ref c) if c.id == new_id));
    }

    #[tokio::test]
    async fn host_facts_come_from_inspect_and_are_kept_for_the_connection() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().expect("a temporary directory");
        let root = dir.path().canonicalize().expect("canonical");
        let project = root.join("project");
        std::fs::create_dir(&project).expect("mkdir");
        std::os::unix::fs::symlink(&project, root.join("link")).expect("link");
        let socket = root.join("agent.sock");
        let _listener = UnixListener::bind(&socket).expect("a socket");
        let bound = root.join("bound");
        std::fs::create_dir(&bound).expect("mkdir");
        let json = serde_json::json!([{
            "Id": ID,
            "Name": "fake",
            "State": {"Running": true},
            "Config": {
                "WorkingDir": "/",
                "Labels": {"devcontainer.local_folder": root.join("link").to_string_lossy()},
            },
            "HostConfig": {"Privileged": true, "CapAdd": null},
            "Mounts": [
                {"Type": "bind", "Source": root.join("link").to_string_lossy(),
                 "Destination": "/workspaces/project", "RW": true},
                {"Type": "bind", "Source": socket.to_string_lossy(),
                 "Destination": "/run/agent.sock", "RW": true},
                {"Type": "volume", "Name": "data", "Destination": "/data", "RW": false},
            ],
        }]);
        let engine = recording_engine(dir.path());
        std::fs::write(dir.path().join("inspect.json"), json.to_string()).expect("write");
        let volume = serde_json::json!([{
            "Name": "data", "Driver": "local",
            "Options": {"type": "none", "o": "bind", "device": bound.to_string_lossy()},
        }]);
        std::fs::write(dir.path().join("volume.json"), volume.to_string()).expect("write");
        let env = fake_env(engine);
        let facts = env.host_facts().await.expect("facts");
        let at = |p: &str| EnvPath::new(p).expect("a path");
        let expected = HostFacts::Container(ContainerFacts {
            id: ID.to_owned(),
            name: ContainerName::new("fake").expect("a name"),
            devcontainer: true,
            // Resolved through the link, as the mounts are.
            project: Some(project.clone()),
            isolation: Isolation {
                privileged: true,
                ..Isolation::default()
            },
            mounts: vec![
                HostMount {
                    source: project,
                    resolved: true,
                    socket: false,
                    destination: at("/workspaces/project"),
                    writable: true,
                },
                HostMount {
                    source: socket,
                    resolved: true,
                    socket: true,
                    destination: at("/run/agent.sock"),
                    writable: true,
                },
                HostMount {
                    source: bound,
                    resolved: true,
                    socket: false,
                    destination: at("/data"),
                    writable: false,
                },
            ],
        });
        assert_eq!(facts, expected);
        // Kept for the connection: the engine is not asked again.
        let asked = |dir: &std::path::Path| {
            std::fs::read_to_string(dir.join("args"))
                .expect("the arguments")
                .lines()
                .filter(|l| *l == "volume")
                .count()
        };
        assert_eq!(asked(dir.path()), 1);
        assert_eq!(env.host_facts().await.expect("facts"), expected);
        assert_eq!(asked(dir.path()), 1);
        // A new connection is checked again.
        env.disconnect().await;
        assert_eq!(env.host_facts().await.expect("facts"), expected);
        assert_eq!(asked(dir.path()), 2);
    }

    #[tokio::test]
    async fn host_facts_fail_closed_on_an_unreadable_report() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        // `fake_engine`'s report has an empty HostConfig; this one has none.
        let json = format!(
            r#"[{{"Id":"{ID}","State":{{"Running":true}},"Config":{{"WorkingDir":"/"}},"Mounts":[]}}]"#
        );
        let env = fake_env(fake_engine_inspecting(dir.path(), &json));
        let error = env.host_facts().await.expect_err("no facts");
        assert_eq!(error.op(), EnvOp::HostCheck);
        assert_eq!(
            error.check_failure(),
            Some(&CheckFailure::Engine(EngineProblem::HostConfig))
        );
        // A volume the engine cannot describe fails it too.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let json = format!(
            r#"[{{"Id":"{ID}","State":{{"Running":true}},"Config":{{}},"HostConfig":{{}},
                "Mounts":[{{"Type":"volume","Name":"v","Destination":"/v"}}]}}]"#
        );
        let env = fake_env(fake_engine_inspecting(dir.path(), &json));
        std::fs::write(dir.path().join("volume.json"), "[]").expect("write");
        let error = env.host_facts().await.expect_err("no facts");
        assert_eq!(
            error.check_failure(),
            Some(&CheckFailure::Engine(EngineProblem::Volume))
        );
    }

    #[tokio::test]
    async fn a_dangling_link_in_the_project_and_a_podman_bind_volume_are_refused() {
        // Review agent-protection H-1 and H-3: neither may pass as the project's own files.
        use crate::core::agent::placement::{Assessment, Finding, GuruDir, PlacementError, assess};
        let dir = tempfile::tempdir().expect("a temporary directory");
        let root = dir.path().canonicalize().expect("canonical");
        let home = root.join("home");
        let project = home.join("src/app");
        std::fs::create_dir_all(&project).expect("mkdir");
        // guru has not made its configuration directory yet.
        let config = home.join(".config/guru");
        std::os::unix::fs::symlink(&config, project.join(".guru-link")).expect("link");
        let json = serde_json::json!([{
            "Id": ID,
            "Name": "fake",
            "State": {"Running": true},
            "Config": {
                "WorkingDir": "/",
                "Labels": {"devcontainer.local_folder": project.to_string_lossy()},
            },
            "HostConfig": {},
            "Mounts": [
                {"Type": "bind", "Source": project.to_string_lossy(),
                 "Destination": "/workspaces/app", "RW": true},
                {"Type": "bind", "Source": project.join(".guru-link").to_string_lossy(),
                 "Destination": "/mnt/cfg", "RW": true},
                {"Type": "volume", "Name": "home", "Destination": "/h", "RW": true},
            ],
        }]);
        let env = fake_env(fake_engine_inspecting(dir.path(), &json.to_string()));
        let volume = serde_json::json!([{
            "Name": "home", "Driver": "local",
            "Options": {"type": "bind", "device": home.to_string_lossy()},
        }]);
        std::fs::write(dir.path().join("volume.json"), volume.to_string()).expect("write");
        let facts = env.host_facts().await.expect("facts");
        let HostFacts::Container(container) = &facts else {
            panic!("container facts, got {facts:?}");
        };
        let sources: Vec<(&std::path::Path, bool)> = container
            .mounts
            .iter()
            .map(|m| (m.source.as_path(), m.resolved))
            .collect();
        assert_eq!(
            sources,
            [
                (project.as_path(), true),
                (config.as_path(), true),
                (home.as_path(), true)
            ]
        );
        let local = LocalDirs {
            home: Some(home.clone()),
            config: Some(config.clone()),
            ..LocalDirs::default()
        };
        let Assessment::Refused(PlacementError::GivesControl { findings, .. }) =
            assess(&facts, &local, None)
        else {
            panic!("refused");
        };
        assert!(
            findings.iter().any(|f| matches!(
                f,
                Finding::MountsGuruDir { source, dir: GuruDir::Config, .. } if *source == config
            )),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|f| matches!(f, Finding::MountsRootOrHome { source, .. } if *source == home)),
            "{findings:?}"
        );
    }

    #[test]
    fn canonical_paths_lose_repeated_and_trailing_slashes() {
        let at = |p: &str| EnvPath::new(p).expect("a path");
        assert_eq!(lexical(&at("/work//a/b/")).to_string(), "/work/a/b");
        assert_eq!(lexical(&at("/")).to_string(), "/");
    }
}
