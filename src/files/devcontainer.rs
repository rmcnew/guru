//! Devcontainer discovery (plan `feature-devcontainer-detection` §5.2): the nearest folder at
//! or above the working directory that holds a devcontainer configuration, in the user's own
//! directories only.
//!
//! A configuration can run commands on this machine once its folder is trusted
//! (`initializeCommand`), so discovery offers only one the user placed. Like Git's ownership
//! check, the walk examines a directory only if the user owns it and not everyone may write it,
//! and it stops at the first other one, at the home directory, and at `/`, none of which is ever
//! a root. Every path is canonical, so a link cannot lead discovery out of the project, and
//! each file is read up to the configuration limit at most.

use crate::config::MAX_CONFIG_BYTES;
use crate::core::devcontainer::{
    DevcontainerConfig, DevcontainerProject, parse_config_name, within,
};
use crate::env::{EnvError, EnvErrorKind, EnvHandle, EnvPath, FileKind};

/// The most configurations collected from the subfolders of `.devcontainer`.
const MAX_SUBFOLDER_CONFIGS: usize = 32;
/// The most subfolders of `.devcontainer` examined, with a configuration or without: each
/// costs the file service a lookup before anyone trusts the folder (review M-2).
const MAX_SUBFOLDERS_EXAMINED: usize = 256;

/// The folder of configurations, and the name of a configuration in it or in its subfolders.
const DEVCONTAINER_DIR: &[u8] = b".devcontainer";
const CONFIG_FILE: &[u8] = b"devcontainer.json";
/// The configuration kept beside the project's files.
const DOT_CONFIG_FILE: &[u8] = b".devcontainer.json";

/// The permission bit that lets everyone write a directory.
const OTHERS_WRITE: u32 = 0o002;

/// Looks for the devcontainer project of `start`, a local directory: the nearest directory at
/// or above it that holds `.devcontainer/devcontainer.json`, `.devcontainer.json`, or
/// `.devcontainer/<folder>/devcontainer.json`, with every configuration it holds, in that
/// order (the subfolders sorted by name: the first 256 examined, at most 32 collected).
///
/// The walk begins at `start`'s canonical name and examines a directory only if `uid` owns it
/// and not everyone may write it; it stops at the first other directory, at `home`, and at
/// `/`. A directory whose owner is unknown counts as another user's. Candidates outside the
/// root (through a link), missing, or not regular files are skipped; a file larger than the
/// configuration limit, or one that is not JSON with comments, is a configuration without a
/// name.
///
/// # Errors
///
/// Returns the first error other than a missing candidate: `start` cannot be canonicalized,
/// a directory cannot be examined, or a candidate cannot be read (permission denied, a loop
/// of links).
pub(crate) async fn find_devcontainer(
    env: &EnvHandle,
    start: &EnvPath,
    home: Option<&EnvPath>,
    uid: u32,
) -> Result<Option<DevcontainerProject>, EnvError> {
    let start = env.canonicalize(start).await?;
    let home = match home {
        Some(home) => Some(canonical_home(env, home).await),
        None => None,
    };
    let mut dir = start.clone();
    loop {
        if dir.as_bytes() == b"/" || home.as_ref() == Some(&dir) {
            return Ok(None);
        }
        let stat = env.stat(&dir).await?;
        if stat.owner != Some(uid) || stat.mode & OTHERS_WRITE != 0 {
            tracing::debug!(
                %dir,
                "devcontainer discovery stops at a directory of another user or one anyone may write"
            );
            return Ok(None);
        }
        let configs = configs_in(env, &dir).await?;
        if !configs.is_empty() {
            return Ok(DevcontainerProject::new(dir, start, configs));
        }
        match dir.parent() {
            Some(parent) if parent != dir => dir = parent,
            _ => return Ok(None),
        }
    }
}

/// `home`'s canonical name, or `home` itself if it has none (it is missing or unreadable).
async fn canonical_home(env: &EnvHandle, home: &EnvPath) -> EnvPath {
    match env.canonicalize(home).await {
        Ok(canonical) => canonical,
        Err(error) => {
            tracing::debug!(%error, "the home directory has no canonical name");
            home.clone()
        }
    }
}

/// The configurations in `root`, a canonical directory, in discovery order.
async fn configs_in(env: &EnvHandle, root: &EnvPath) -> Result<Vec<DevcontainerConfig>, EnvError> {
    let mut configs = Vec::new();
    let Ok(dir) = root.join(DEVCONTAINER_DIR) else {
        return Ok(configs);
    };
    if let Ok(path) = dir.join(CONFIG_FILE) {
        candidate(env, root, &path, &mut configs).await?;
    }
    if let Ok(path) = root.join(DOT_CONFIG_FILE) {
        candidate(env, root, &path, &mut configs).await?;
    }
    subfolder_configs(env, root, &dir, &mut configs).await?;
    Ok(configs)
}

/// The configurations of the subfolders of `dir`, `root`'s `.devcontainer`, sorted by name.
async fn subfolder_configs(
    env: &EnvHandle,
    root: &EnvPath,
    dir: &EnvPath,
    configs: &mut Vec<DevcontainerConfig>,
) -> Result<(), EnvError> {
    let canonical = match env.canonicalize(dir).await {
        Ok(canonical) => canonical,
        Err(e) if missing(e.kind()) => return Ok(()),
        Err(e) => return Err(e),
    };
    if !within(root, &canonical) {
        tracing::warn!(%dir, "a .devcontainer folder that leads outside its project is skipped");
        return Ok(());
    }
    let entries = match env.read_dir(&canonical).await {
        Ok(entries) => entries,
        Err(e) if missing(e.kind()) => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut folders: Vec<Vec<u8>> = entries
        .into_iter()
        .filter(|entry| matches!(entry.kind, FileKind::Directory | FileKind::Symlink))
        .map(|entry| entry.name)
        .collect();
    folders.sort_unstable();
    let mut collected = 0;
    for (index, name) in folders.iter().enumerate() {
        if collected == MAX_SUBFOLDER_CONFIGS {
            tracing::warn!(
                %dir,
                ignored = folders.len() - index,
                "devcontainer discovery keeps {MAX_SUBFOLDER_CONFIGS} subfolder configurations"
            );
            break;
        }
        if index == MAX_SUBFOLDERS_EXAMINED {
            tracing::warn!(
                %dir,
                ignored = folders.len() - index,
                "devcontainer discovery examines {MAX_SUBFOLDERS_EXAMINED} subfolders"
            );
            break;
        }
        let Ok(path) = canonical.join(name).and_then(|p| p.join(CONFIG_FILE)) else {
            continue;
        };
        let before = configs.len();
        candidate(env, root, &path, configs).await?;
        if configs.len() > before {
            collected += 1;
        }
    }
    Ok(())
}

/// Adds the configuration at `path` to `configs`, under its canonical name, if it is a
/// regular file inside `root` and not already there.
async fn candidate(
    env: &EnvHandle,
    root: &EnvPath,
    path: &EnvPath,
    configs: &mut Vec<DevcontainerConfig>,
) -> Result<(), EnvError> {
    let canonical = match env.canonicalize(path).await {
        Ok(canonical) => canonical,
        Err(e) if missing(e.kind()) => return Ok(()),
        Err(e) => return Err(e),
    };
    if !within(root, &canonical) {
        tracing::warn!(%path, "a devcontainer configuration that leads outside its project is skipped");
        return Ok(());
    }
    if configs.iter().any(|config| config.path() == &canonical) {
        return Ok(());
    }
    let stat = match env.stat(&canonical).await {
        Ok(stat) => stat,
        Err(e) if missing(e.kind()) => return Ok(()),
        Err(e) => return Err(e),
    };
    if stat.kind != FileKind::File {
        tracing::debug!(%canonical, "a devcontainer configuration that is not a file is skipped");
        return Ok(());
    }
    let too_large = || {
        tracing::warn!(
            %canonical,
            "a devcontainer configuration larger than {MAX_CONFIG_BYTES} bytes is offered without its name"
        );
    };
    let limit = u64::try_from(MAX_CONFIG_BYTES).unwrap_or(u64::MAX);
    let name = if stat.size > limit {
        too_large();
        None
    } else {
        match env.read_to_end(&canonical, MAX_CONFIG_BYTES).await {
            Ok(bytes) => name_of(&canonical, bytes),
            Err(e) if e.kind() == EnvErrorKind::TooLarge => {
                too_large();
                None
            }
            Err(e) if missing(e.kind()) || not_a_file(e.kind()) => return Ok(()),
            Err(e) => return Err(e),
        }
    };
    configs.push(DevcontainerConfig::new(canonical, name));
    Ok(())
}

/// The `name` of the configuration `path`, whose text is `bytes`; `None` if it has none or
/// cannot be read as JSON with comments, which is logged.
fn name_of(path: &EnvPath, bytes: Vec<u8>) -> Option<String> {
    let Ok(text) = String::from_utf8(bytes) else {
        tracing::warn!(%path, "a devcontainer configuration that is not UTF-8 is offered without its name");
        return None;
    };
    match parse_config_name(&text) {
        Ok(name) => name,
        Err(error) => {
            tracing::warn!(%path, %error, "a devcontainer configuration is offered without its name");
            None
        }
    }
}

/// Whether an error means that the candidate is not there.
fn missing(kind: EnvErrorKind) -> bool {
    matches!(kind, EnvErrorKind::NotFound | EnvErrorKind::NotADirectory)
}

/// Whether an error from reading means that the candidate is not a regular file (it became a
/// directory, a pipe, or a device after it was examined).
fn not_a_file(kind: EnvErrorKind) -> bool {
    matches!(
        kind,
        EnvErrorKind::IsADirectory | EnvErrorKind::InvalidInput
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::env::{EnvOp, LocalEnv};
    use crate::testing::MemoryEnv;

    const ME: u32 = 1000;

    fn p(path: &str) -> EnvPath {
        EnvPath::new(path).expect("an absolute path")
    }

    /// A file system with the home directory `/home/me`, owned by the user, as `/home` is by
    /// root.
    fn home_env() -> MemoryEnv {
        let env = MemoryEnv::new();
        env.add_file(&p("/home/me/.profile"), "");
        env.set_owner(&p("/"), 0);
        env.set_owner(&p("/home/me"), ME);
        env
    }

    async fn find(env: &MemoryEnv, start: &str) -> Result<Option<DevcontainerProject>, EnvError> {
        let handle = EnvHandle::new(Arc::new(env.clone()));
        find_devcontainer(&handle, &p(start), Some(&p("/home/me")), ME).await
    }

    async fn found(env: &MemoryEnv, start: &str) -> Option<DevcontainerProject> {
        find(env, start).await.expect("discovery succeeds")
    }

    fn paths(project: &DevcontainerProject) -> Vec<String> {
        project
            .configs()
            .iter()
            .map(|c| c.path().to_string())
            .collect()
    }

    #[tokio::test]
    async fn the_nearest_root_wins() {
        let env = home_env();
        env.add_file(&p("/home/me/src/.devcontainer.json"), "{}");
        env.add_file(&p("/home/me/src/app/.devcontainer/devcontainer.json"), "{}");
        env.add_file(&p("/home/me/src/app/crates/core/lib.rs"), "");
        let project = found(&env, "/home/me/src/app/crates/core")
            .await
            .expect("a project");
        assert_eq!(project.root(), &p("/home/me/src/app"));
        assert_eq!(project.start(), &p("/home/me/src/app/crates/core"));
        assert_eq!(
            paths(&project),
            ["/home/me/src/app/.devcontainer/devcontainer.json"]
        );
    }

    #[tokio::test]
    async fn each_location_is_found() {
        for file in [
            ".devcontainer/devcontainer.json",
            ".devcontainer.json",
            ".devcontainer/rust/devcontainer.json",
        ] {
            let env = home_env();
            let path = format!("/home/me/app/{file}");
            env.add_file(&p(&path), r#"{"name": "App"}"#);
            let project = found(&env, "/home/me/app").await.expect(file);
            assert_eq!(paths(&project), std::slice::from_ref(&path), "{file}");
            assert_eq!(project.configs()[0].name(), Some("App"), "{file}");
        }
    }

    #[tokio::test]
    async fn every_configuration_of_the_root_is_collected_in_order() {
        let env = home_env();
        for file in [
            ".devcontainer/zeta/devcontainer.json",
            ".devcontainer/alpha/devcontainer.json",
            ".devcontainer.json",
            ".devcontainer/devcontainer.json",
        ] {
            env.add_file(&p(&format!("/home/me/app/{file}")), "{}");
        }
        // A file in `.devcontainer`, and a folder without a configuration, are not ones.
        env.add_file(&p("/home/me/app/.devcontainer/Dockerfile"), "");
        env.add_file(&p("/home/me/app/.devcontainer/empty/README"), "");
        let project = found(&env, "/home/me/app").await.expect("a project");
        assert_eq!(
            paths(&project),
            [
                "/home/me/app/.devcontainer/devcontainer.json",
                "/home/me/app/.devcontainer.json",
                "/home/me/app/.devcontainer/alpha/devcontainer.json",
                "/home/me/app/.devcontainer/zeta/devcontainer.json",
            ]
        );
    }

    #[tokio::test]
    async fn the_working_directory_is_canonical() {
        let env = home_env();
        env.add_file(&p("/home/me/src/app/.devcontainer.json"), "{}");
        env.add_file(&p("/home/me/src/app/sub/main.rs"), "");
        env.add_symlink(&p("/home/me/app"), b"src/app");
        let project = found(&env, "/home/me/app/sub").await.expect("a project");
        assert_eq!(project.root(), &p("/home/me/src/app"));
        assert_eq!(project.start(), &p("/home/me/src/app/sub"));
        assert_eq!(paths(&project), ["/home/me/src/app/.devcontainer.json"]);
    }

    #[tokio::test]
    async fn the_home_directory_is_compared_by_its_canonical_name() {
        // `/home` is a link to `/var/home`, as on some systems.
        let env = MemoryEnv::new();
        env.add_file(&p("/var/home/me/.devcontainer.json"), "{}");
        env.add_file(&p("/var/home/me/src/app/main.rs"), "");
        env.add_symlink(&p("/home"), b"/var/home");
        env.set_owner(&p("/"), 0);
        env.set_owner(&p("/var/home/me"), ME);
        assert_eq!(found(&env, "/home/me/src/app").await, None);
        env.add_file(&p("/var/home/me/src/app/.devcontainer.json"), "{}");
        let project = found(&env, "/home/me/src/app").await.expect("a project");
        assert_eq!(project.root(), &p("/var/home/me/src/app"));
        assert_eq!(project.start(), &p("/var/home/me/src/app"));
    }

    #[tokio::test]
    async fn home_is_never_a_root() {
        let env = home_env();
        env.add_file(&p("/home/me/.devcontainer/devcontainer.json"), "{}");
        env.add_file(&p("/home/me/src/app/main.rs"), "");
        assert_eq!(found(&env, "/home/me/src/app").await, None);
        // Also when guru starts there.
        assert_eq!(found(&env, "/home/me").await, None);
    }

    #[tokio::test]
    async fn slash_is_never_a_root() {
        let env = MemoryEnv::new();
        env.add_file(&p("/.devcontainer.json"), "{}");
        env.add_file(&p("/srv/app/main.rs"), "");
        env.set_owner(&p("/"), ME);
        assert_eq!(found(&env, "/srv/app").await, None);
        assert_eq!(found(&env, "/").await, None);
    }

    #[tokio::test]
    async fn a_world_writable_parent_stops_the_search() {
        let env = home_env();
        env.add_file(&p("/home/me/shared/.devcontainer.json"), "{}");
        env.add_file(&p("/home/me/shared/app/main.rs"), "");
        env.set_mode(&p("/home/me/shared"), 0o777);
        assert_eq!(found(&env, "/home/me/shared/app").await, None);
        assert_eq!(found(&env, "/home/me/shared").await, None);
        // `/tmp`: another user could plant a configuration there.
        env.add_file(&p("/tmp/.devcontainer.json"), "{}");
        env.add_file(&p("/tmp/mine/main.rs"), "");
        env.set_mode(&p("/tmp"), 0o1777);
        env.set_owner(&p("/tmp/mine"), ME);
        assert_eq!(found(&env, "/tmp/mine").await, None);
        env.add_file(&p("/tmp/mine/.devcontainer.json"), "{}");
        let project = found(&env, "/tmp/mine")
            .await
            .expect("the user's own folder");
        assert_eq!(project.root(), &p("/tmp/mine"));
    }

    #[tokio::test]
    async fn a_parent_of_another_user_stops_the_search() {
        let env = home_env();
        env.add_file(&p("/home/me/theirs/.devcontainer.json"), "{}");
        env.add_file(&p("/home/me/theirs/app/main.rs"), "");
        env.set_owner(&p("/home/me/theirs"), 1001);
        env.set_owner(&p("/home/me/theirs/app"), ME);
        assert_eq!(found(&env, "/home/me/theirs/app").await, None);
        // Outside the home directory, the walk stops at the first directory root owns.
        env.add_file(&p("/srv/.devcontainer.json"), "{}");
        env.add_file(&p("/srv/app/main.rs"), "");
        env.set_owner(&p("/srv/app"), ME);
        assert_eq!(found(&env, "/srv/app").await, None);
    }

    #[tokio::test]
    async fn a_directory_without_an_owner_counts_as_another_users() {
        let env = MemoryEnv::new();
        env.add_file(&p("/home/me/app/.devcontainer.json"), "{}");
        assert_eq!(found(&env, "/home/me/app").await, None);
    }

    #[tokio::test]
    async fn for_root_its_directories_are_its_own() {
        let env = MemoryEnv::new();
        env.add_file(&p("/srv/.devcontainer.json"), "{}");
        env.add_file(&p("/srv/app/main.rs"), "");
        env.set_owner(&p("/"), 0);
        let handle = EnvHandle::new(Arc::new(env.clone()));
        let project = find_devcontainer(&handle, &p("/srv/app"), Some(&p("/root")), 0)
            .await
            .expect("discovery succeeds")
            .expect("a project");
        assert_eq!(project.root(), &p("/srv"));
        assert_eq!(project.start(), &p("/srv/app"));
    }

    #[tokio::test]
    async fn a_configuration_linked_outside_the_root_is_skipped_unread() {
        let env = home_env();
        env.add_file(&p("/home/me/secret.json"), r#"{"name": "secret"}"#);
        env.add_file(&p("/home/me/app/main.rs"), "");
        env.add_symlink(&p("/home/me/app/.devcontainer.json"), b"../secret.json");
        assert_eq!(found(&env, "/home/me/app").await, None);
        assert_eq!(env.read_count(&p("/home/me/secret.json")), 0);
    }

    #[tokio::test]
    async fn a_linked_devcontainer_folder_outside_the_root_is_skipped_unread() {
        let env = home_env();
        env.add_file(&p("/home/me/elsewhere/devcontainer.json"), "{}");
        env.add_file(&p("/home/me/elsewhere/rust/devcontainer.json"), "{}");
        env.add_file(&p("/home/me/app/main.rs"), "");
        env.add_symlink(&p("/home/me/app/.devcontainer"), b"/home/me/elsewhere");
        assert_eq!(found(&env, "/home/me/app").await, None);
        assert_eq!(
            env.read_count(&p("/home/me/elsewhere/devcontainer.json")),
            0
        );
        assert_eq!(
            env.read_count(&p("/home/me/elsewhere/rust/devcontainer.json")),
            0
        );
    }

    #[tokio::test]
    async fn a_link_inside_the_root_is_followed_once() {
        let env = home_env();
        env.add_file(&p("/home/me/app/.devcontainer/devcontainer.json"), "{}");
        env.add_symlink(
            &p("/home/me/app/.devcontainer.json"),
            b".devcontainer/devcontainer.json",
        );
        let project = found(&env, "/home/me/app").await.expect("a project");
        assert_eq!(
            paths(&project),
            ["/home/me/app/.devcontainer/devcontainer.json"]
        );
    }

    #[tokio::test]
    async fn a_directory_named_like_a_configuration_is_skipped() {
        let env = home_env();
        env.add_file(&p("/home/me/app/.devcontainer.json/README"), "");
        env.add_file(
            &p("/home/me/app/.devcontainer/devcontainer.json/README"),
            "",
        );
        assert_eq!(found(&env, "/home/me/app").await, None);
        env.add_file(
            &p("/home/me/app/.devcontainer/rust/devcontainer.json"),
            "{}",
        );
        let project = found(&env, "/home/me/app")
            .await
            .expect("discovery goes on");
        assert_eq!(
            paths(&project),
            ["/home/me/app/.devcontainer/rust/devcontainer.json"]
        );
    }

    /// Makes `dir` and its `.devcontainer` folder with a mode not everyone may write, whatever
    /// the umask: discovery never examines a folder anyone may write (review H-1).
    fn project_dir(dir: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        let configs = dir.join(".devcontainer");
        std::fs::create_dir_all(&configs).expect("the folders");
        for folder in [dir, configs.as_path()] {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755))
                .expect("the folder's mode");
        }
    }

    #[tokio::test]
    async fn a_pipe_is_skipped() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let app = dir.path().join("app");
        project_dir(&app);
        rustix::fs::mknodat(
            rustix::fs::CWD,
            app.join(".devcontainer.json"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .expect("a pipe");
        std::fs::write(app.join(".devcontainer/devcontainer.json"), "{}").expect("a file");
        let handle = EnvHandle::new(Arc::new(LocalEnv::new()));
        let start = EnvPath::from_local(&app).expect("a local path");
        let uid = rustix::process::geteuid().as_raw();
        let project = find_devcontainer(&handle, &start, None, uid)
            .await
            .expect("discovery succeeds")
            .expect("a project");
        assert_eq!(project.configs().len(), 1);
        assert!(
            project.configs()[0]
                .path()
                .as_bytes()
                .ends_with(b"/.devcontainer/devcontainer.json")
        );
    }

    /// The variable that marks the child process of
    /// `the_tests_on_this_machine_pass_whatever_the_umask`.
    const UMASK_CHILD: &str = "GURU_TEST_UMASK_CHILD";

    /// Discovery on this machine finds the tests' projects whatever the umask (review H-1):
    /// they run again in a child process with `umask 000`, where a folder made without a mode
    /// is one everyone may write, which discovery never examines.
    #[test]
    fn the_tests_on_this_machine_pass_whatever_the_umask() {
        use std::os::unix::fs::PermissionsExt;
        let name = "files::devcontainer::tests::the_tests_on_this_machine_pass_whatever_the_umask";
        if std::env::var_os(UMASK_CHILD).is_some() {
            let probe = tempfile::tempdir().expect("a temporary directory");
            let mode = std::fs::metadata(probe.path())
                .expect("its mode")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o777, "the child runs with umask 000");
            a_pipe_is_skipped();
            return;
        }
        let output = std::process::Command::new("sh")
            .args(["-c", "umask 000 && exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().expect("the test binary"))
            .args([name, "--exact"])
            .env(UMASK_CHILD, "1")
            .output()
            .expect("the test binary runs");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains(&format!("{name} ... ok")), "{stdout}");
    }

    #[tokio::test]
    async fn discovery_limits_hold() {
        let env = home_env();
        for n in 0..40 {
            env.add_file(
                &p(&format!(
                    "/home/me/app/.devcontainer/f{n:02}/devcontainer.json"
                )),
                "{}",
            );
        }
        let project = found(&env, "/home/me/app").await.expect("a project");
        assert_eq!(project.configs().len(), MAX_SUBFOLDER_CONFIGS);
        assert!(paths(&project)[31].ends_with("/f31/devcontainer.json"));
        assert_eq!(
            env.read_count(&p("/home/me/app/.devcontainer/f32/devcontainer.json")),
            0
        );
    }

    #[tokio::test]
    async fn discovery_examines_at_most_256_subfolders() {
        // Folders without a configuration count too (review M-2): each costs the file
        // service a lookup before anyone trusts the folder.
        let env = home_env();
        for n in 0..MAX_SUBFOLDERS_EXAMINED - 1 {
            env.add_file(
                &p(&format!("/home/me/app/.devcontainer/e{n:04}/README")),
                "",
            );
        }
        let last = format!(
            "/home/me/app/.devcontainer/e{:04}/devcontainer.json",
            MAX_SUBFOLDERS_EXAMINED - 1
        );
        let beyond =
            format!("/home/me/app/.devcontainer/e{MAX_SUBFOLDERS_EXAMINED:04}/devcontainer.json");
        env.add_file(&p(&last), "{}");
        env.add_file(&p(&beyond), "{}");
        let project = found(&env, "/home/me/app").await.expect("a project");
        assert_eq!(paths(&project), [last]);
        assert_eq!(env.read_count(&p(&beyond)), 0);
    }

    #[tokio::test]
    async fn a_loop_of_links_is_an_error() {
        // Review L-2: a loop is not a missing candidate, which discovery would skip.
        let env = home_env();
        env.add_file(&p("/home/me/app/main.rs"), "");
        env.add_symlink(&p("/home/me/app/.devcontainer.json"), b".devcontainer.json");
        let error = find(&env, "/home/me/app").await.expect_err("an error");
        assert_eq!(error.kind(), EnvErrorKind::SymlinkLoop);
        // The same on this machine.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let app = dir.path().join("app");
        project_dir(&app);
        std::os::unix::fs::symlink(".devcontainer.json", app.join(".devcontainer.json"))
            .expect("a loop");
        let handle = EnvHandle::new(Arc::new(LocalEnv::new()));
        let start = EnvPath::from_local(&app).expect("a local path");
        let uid = rustix::process::geteuid().as_raw();
        let error = find_devcontainer(&handle, &start, None, uid)
            .await
            .expect_err("an error");
        assert_eq!(error.kind(), EnvErrorKind::SymlinkLoop);
    }

    #[tokio::test]
    async fn a_file_over_the_limit_is_offered_without_a_name_and_not_read() {
        let env = home_env();
        let mut text = br#"{"name": "Big"}"#.to_vec();
        text.resize(MAX_CONFIG_BYTES + 1, b' ');
        env.add_file(&p("/home/me/app/.devcontainer.json"), text);
        let project = found(&env, "/home/me/app").await.expect("a project");
        assert_eq!(project.configs().len(), 1);
        assert_eq!(project.configs()[0].name(), None);
        assert_eq!(env.read_count(&p("/home/me/app/.devcontainer.json")), 0);
    }

    #[tokio::test]
    async fn a_file_at_the_limit_is_read() {
        let env = home_env();
        let mut text = br#"{"name": "Big"}"#.to_vec();
        text.resize(MAX_CONFIG_BYTES, b' ');
        env.add_file(&p("/home/me/app/.devcontainer.json"), text);
        let project = found(&env, "/home/me/app").await.expect("a project");
        assert_eq!(project.configs()[0].name(), Some("Big"));
    }

    #[tokio::test]
    async fn a_configuration_that_is_not_json_has_no_name() {
        let env = home_env();
        env.add_file(&p("/home/me/app/.devcontainer.json"), "name: App");
        env.add_file(
            &p("/home/me/app/.devcontainer/devcontainer.json"),
            b"{\"name\": \"\xff\"}".to_vec(),
        );
        let project = found(&env, "/home/me/app").await.expect("a project");
        let names: Vec<Option<&str>> = project.configs().iter().map(|c| c.name()).collect();
        assert_eq!(names, [None, None]);
    }

    #[tokio::test]
    async fn a_permission_error_is_carried_in_the_answer() {
        let env = home_env();
        env.add_file(&p("/home/me/app/.devcontainer.json"), "{}");
        env.fail_next(EnvOp::Read, EnvErrorKind::PermissionDenied);
        let error = find(&env, "/home/me/app").await.expect_err("an error");
        assert_eq!(error.kind(), EnvErrorKind::PermissionDenied);
        env.fail_next(EnvOp::Stat, EnvErrorKind::PermissionDenied);
        let error = find(&env, "/home/me/app").await.expect_err("an error");
        assert_eq!(error.kind(), EnvErrorKind::PermissionDenied);
        let error = find(&env, "/home/me/missing").await.expect_err("an error");
        assert_eq!(error.kind(), EnvErrorKind::NotFound);
    }

    #[tokio::test]
    async fn detection_runs_no_program() {
        let env = home_env();
        env.add_file(&p("/home/me/app/.devcontainer.json"), "{}");
        assert!(found(&env, "/home/me/app").await.is_some());
        assert!(env.spawned().is_empty());
    }
}
