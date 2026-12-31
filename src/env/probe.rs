//! Probe files for the host check of an SSH host (plan agent-protection §5.6).
//!
//! Before the first agent on a connection, guru writes a new random token to a new file in
//! each of its private directories on this machine, and asks the host to read the same paths.
//! A host that reads a token back shares that directory with this machine. The files are made
//! here so that nothing else can have made them: the directory is opened without following a
//! link and must belong to the user guru runs as, and the file is created exclusively, mode
//! 0600, inside the directory opened. A guard removes it when the probe ends, whatever the
//! outcome, and files a crash left behind are removed at the next start.

use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use zeroize::Zeroizing;

/// The start of every probe file's name.
pub(crate) const PROBE_PREFIX: &str = ".guru-probe-";

/// How old a probe file must be before the startup cleanup removes it: a younger one may
/// belong to the probe of another guru running now.
pub(crate) const STALE_AFTER: Duration = Duration::from_secs(3600);

/// A new random token of 256 bits, as 64 lowercase hex digits, from the system's random
/// source.
///
/// # Errors
///
/// Returns the error of reading `/dev/urandom`.
pub(crate) fn random_token() -> io::Result<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    std::fs::File::open("/dev/urandom")?.read_exact(bytes.as_mut())?;
    let mut token = Zeroizing::new(String::with_capacity(64));
    for byte in bytes.iter() {
        use std::fmt::Write as _;
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

/// Opens `dir` for the `*at` calls: a directory, not through a link, that belongs to the user
/// guru runs as.
fn open_own_dir(dir: &Path) -> io::Result<OwnedFd> {
    let fd = rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let stat = rustix::fs::fstat(&fd)?;
    if stat.st_uid != rustix::process::geteuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the directory belongs to another user",
        ));
    }
    Ok(fd)
}

/// A probe file, removed when dropped.
#[derive(Debug)]
pub(crate) struct ProbeFile {
    dir: OwnedFd,
    name: String,
    path: PathBuf,
}

impl ProbeFile {
    /// Creates a new probe file in `dir` that holds `token`, with no line break.
    ///
    /// # Errors
    ///
    /// Returns an error if `dir` is a link, not a directory, or belongs to another user, or if
    /// the file cannot be created or written.
    pub(crate) fn create(dir: &Path, token: &str) -> io::Result<Self> {
        let fd = open_own_dir(dir)?;
        let name = format!("{PROBE_PREFIX}{}", random_token()?.get(..16).unwrap_or("0"));
        let file = rustix::fs::openat(
            &fd,
            name.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?;
        // From here on the guard removes the file, even if writing it fails.
        let probe = Self {
            dir: fd,
            path: dir.join(&name),
            name,
        };
        let mut file = std::fs::File::from(file);
        io::Write::write_all(&mut file, token.as_bytes())?;
        Ok(probe)
    }

    /// The file's path, as the host is asked to read it.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ProbeFile {
    fn drop(&mut self) {
        let _ = rustix::fs::unlinkat(&self.dir, self.name.as_str(), AtFlags::empty());
    }
}

/// Removes the probe files a crash left in `dir`: regular files whose names start with
/// [`PROBE_PREFIX`], that belong to the user guru runs as, and that are older than
/// `older_than`. Links are not followed. Returns how many were removed.
///
/// # Errors
///
/// Returns an error if `dir` cannot be opened as the user's own directory or listed.
pub(crate) fn remove_stale_probes(dir: &Path, older_than: Duration) -> io::Result<usize> {
    remove_stale_in(&open_own_dir(dir)?, older_than)
}

/// [`remove_stale_probes`] in the directory opened as `fd`: it is listed, inspected, and
/// changed only through `fd`, never again by its path, which could lead elsewhere by then
/// (review agent-protection L-1).
fn remove_stale_in(fd: &OwnedFd, older_than: Duration) -> io::Result<usize> {
    let own = rustix::process::geteuid().as_raw();
    let now = SystemTime::now();
    let mut removed = 0;
    for entry in rustix::fs::Dir::read_from(fd)? {
        let entry = entry?;
        let Some(name) = entry
            .file_name()
            .to_str()
            .ok()
            .filter(|n| n.starts_with(PROBE_PREFIX))
        else {
            continue;
        };
        // Looked at inside the directory opened, without following a link.
        let Ok(stat) = rustix::fs::statat(fd, name, AtFlags::SYMLINK_NOFOLLOW) else {
            continue;
        };
        let modified = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(
            u64::try_from(stat.st_mtime).unwrap_or(0),
        ));
        let old = modified
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > older_than);
        if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
            && stat.st_uid == own
            && old
            && rustix::fs::unlinkat(fd, name, AtFlags::empty()).is_ok()
        {
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn tokens_are_distinct_hex_of_256_bits() {
        let a = random_token().expect("a token");
        let b = random_token().expect("a token");
        assert_eq!(a.len(), 64);
        assert!(
            a.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(*a, *b);
    }

    #[test]
    fn a_probe_file_is_private_holds_its_token_and_goes_with_its_guard() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let token = random_token().expect("a token");
        let probe = ProbeFile::create(dir.path(), &token).expect("a probe");
        let path = probe.path().to_path_buf();
        assert!(path.starts_with(dir.path()));
        assert!(
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(PROBE_PREFIX))
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), *token);
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let other = ProbeFile::create(dir.path(), &token).expect("another probe");
        assert_ne!(other.path(), path, "each probe has a file of its own");
        drop(probe);
        assert!(!path.exists());
        drop(other);
        assert_eq!(std::fs::read_dir(dir.path()).expect("list").count(), 0);
    }

    #[test]
    fn a_probe_is_never_made_through_a_link_or_outside_a_directory() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let real = dir.path().join("real");
        std::fs::create_dir(&real).expect("mkdir");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("link");
        assert!(ProbeFile::create(&link, "t").is_err());
        let file = dir.path().join("file");
        std::fs::write(&file, "").expect("write");
        assert!(ProbeFile::create(&file, "t").is_err());
        assert!(ProbeFile::create(&dir.path().join("missing"), "t").is_err());
        assert_eq!(std::fs::read_dir(&real).expect("list").count(), 0);
    }

    #[test]
    fn stale_probes_are_removed_by_age_and_kind_only() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let old = SystemTime::now() - Duration::from_secs(7200);
        let make = |name: &str, age: SystemTime| {
            let path = dir.path().join(name);
            let file = std::fs::File::create(&path).expect("create");
            file.set_modified(age).expect("set the time");
            path
        };
        let stale = make(".guru-probe-0123456789abcdef", old);
        let young = make(".guru-probe-fedcba9876543210", SystemTime::now());
        let unrelated = make("notes", old);
        // A link named like a probe is not followed, nor removed.
        let target = make("target", old);
        let link = dir.path().join(".guru-probe-link");
        std::os::unix::fs::symlink(&target, &link).expect("link");
        let removed = remove_stale_probes(dir.path(), STALE_AFTER).expect("cleaned");
        assert_eq!(removed, 1);
        assert!(!stale.exists());
        assert!(young.exists());
        assert!(unrelated.exists());
        assert!(target.exists());
        assert!(link.symlink_metadata().is_ok());
    }

    #[test]
    fn stale_probes_are_removed_from_the_directory_opened_even_if_its_path_moves() {
        // Review agent-protection L-1: the directory was listed again by its path, which a
        // link put there after it was opened could send elsewhere.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let old = SystemTime::now() - Duration::from_secs(7200);
        let make = |path: &Path| {
            let file = std::fs::File::create(path).expect("create");
            file.set_modified(old).expect("set the time");
        };
        let opened = dir.path().join("opened");
        std::fs::create_dir(&opened).expect("mkdir");
        make(&opened.join(".guru-probe-0123456789abcdef"));
        let fd = open_own_dir(&opened).expect("opened");
        // The path now leads to another directory, with a probe of another name.
        let moved = dir.path().join("moved");
        std::fs::rename(&opened, &moved).expect("rename");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("mkdir");
        make(&elsewhere.join(".guru-probe-fedcba9876543210"));
        std::os::unix::fs::symlink(&elsewhere, &opened).expect("link");
        assert_eq!(remove_stale_in(&fd, STALE_AFTER).expect("cleaned"), 1);
        assert!(!moved.join(".guru-probe-0123456789abcdef").exists());
        assert!(elsewhere.join(".guru-probe-fedcba9876543210").exists());
    }
}
