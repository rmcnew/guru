# Code Review: Agent Protection (`agent-protection`)

- **Commit Reviewed:** `4313ab381932c86052c07bd1ffd251fc4bad9f06f59ca9f88fda63823fb04ea9` (`agent protection implementation`) — 52 files changed (+7,137 / −267 lines)
- **Branch:** `agent-protection` (`HEAD` at `4313ab38`)
- **Reference Specifications:**
  - [agent-protection_2026-12-31.md](file:///workspaces/guru/designs/agent-protection_2026-12-31.md) (design review of 2026-12-31)
  - [agent-protection_2026-12-31.md](file:///workspaces/guru/plans/agent-protection_2026-12-31.md) (§1–§16, including §15 resolutions `H-1`–`L-3`, `R1`–`R16`, `E1`–`E10`, `D1`–`D12`)
  - [initial_design_2026-12-13.md](file:///workspaces/guru/designs/completed/initial_design_2026-12-13.md) (§4.2 layering, §10.3 SSH, §10.4 containers, §16 ACP agent pane, §21 security model, D24, D34 contracts)
  - [security_review_2026-12-25.md](file:///workspaces/guru/designs/completed/security_review_2026-12-25.md)
  - [AGENTS.md](file:///workspaces/guru/AGENTS.md) and [rust-instructions.md](file:///workspaces/guru/rust-instructions.md)

---

## 1. Executive Summary

Commit `4313ab38` implements **Phases P1, P2, P3, P4, and P6** of the six-phase agent-protection plan in [agent-protection_2026-12-31.md](file:///workspaces/guru/plans/agent-protection_2026-12-31.md) §8:

- **Non-local agent placement & defense-in-depth (`E1`–`E8`, Phase P1):**
  - Pure placement model in [placement.rs](file:///workspaces/guru/src/core/agent/placement.rs) (`AgentHost`, `HostFacts`, `ContainerFacts`, `SshFacts`, `LocalDirs`, `Finding`, `Tier`, `Acknowledged`, `Assessment`, `PlacementError`, `CheckFailure`, `parse_probe_output`, and `assess`), wired into [error.rs](file:///workspaces/guru/src/error.rs#L99) (`Error::AgentPlacement`) and [error_types.rs](file:///workspaces/guru/tests/error_types.rs#L29-L32).
  - Non-local environment facade `AgentEnvs` in [agent.rs](file:///workspaces/guru/src/env/agent.rs), refusing `EnvId::Local` at construction/resolution with `contracts` + release-mode `core::violation::report`, backed by the static source-tree tripwire in [layering.rs](file:///workspaces/guru/tests/layering.rs#L33-L38) and [layering.rs](file:///workspaces/guru/tests/layering.rs#L354-L428).
  - Non-local shell sign-in enforcement (`E7`) via `ShellOrigin::AgentSignIn(AgentHost)` and `check_shell_job` in [event.rs](file:///workspaces/guru/src/core/event.rs#L510-L629), checked in [dispatch.rs](file:///workspaces/guru/src/app/dispatch.rs#L978-L985) and before terminal release in [event_loop.rs](file:///workspaces/guru/src/app/event_loop.rs#L238-L250) and [jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L600-L601) / [jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L731-L735).
- **Host-check lifecycle, container `Id` pinning (`E10`), and container isolation checks (Phases P2 & P4):**
  - `Environment::agent_host_facts` (defaulting fail-closed) and `EnvHandle::agent_host_facts` (`is_of` contract + release-mode `EnvOp::HostCheck` check) in [env/mod.rs](file:///workspaces/guru/src/env/mod.rs#L951-L959) and [env/mod.rs](file:///workspaces/guru/src/env/mod.rs#L1083-L1119), with shared conformance test `check_host_facts` in [conformance.rs](file:///workspaces/guru/src/testing/conformance.rs#L451-L466).
  - `Phase::Checking`, asynchronous per-session host checks, `Internal::HostQuestion` (`Phase::Down` reset for `"Start anyway"`), and `StartFailed.details` in [service.rs](file:///workspaces/guru/src/acp/service.rs#L345-L445) and [service.rs](file:///workspaces/guru/src/acp/service.rs#L1019-L1065), paired with capped `Question::Host` prompts and container-`Id`-bound session acknowledgements in [editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L139-L172) and [editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L664-L735).
  - Container inspection of all declared mounts, `local` bind volumes, and `HostConfig` dialects, plus `Id`-pinned `exec` commands and `lost()` / `is_gone()` container recreation handling in [container.rs](file:///workspaces/guru/src/env/container.rs#L265-L586) and [container.rs](file:///workspaces/guru/src/env/container.rs#L1050-L1135).
- **SSH forwarding hardening (`E9`) and same-machine/shared-FS probes (Phase P3):**
  - `CONTROL_TAG = b"guru-ssh-2\0"` socket salting, `NO_FORWARDING` on every `ssh` invocation, and 15-second token-probe host checks in [ssh.rs](file:///workspaces/guru/src/env/ssh.rs#L59-L80) and [ssh.rs](file:///workspaces/guru/src/env/ssh.rs#L1254-L1525), using `O_CREAT | O_EXCL | O_NOFOLLOW` mode `0600` zeroized token files and startup stale-probe cleanup in [probe.rs](file:///workspaces/guru/src/env/probe.rs) and [app/mod.rs](file:///workspaces/guru/src/app/mod.rs#L921-L952).
- **Bind-mount buffer mapping across local and container views (Phase P6):**
  - `MountMap`, `EnvInfo::local_path`, and `EnvInfo::container_path` (with `#[ensures]` round-trip contract) in [remote.rs](file:///workspaces/guru/src/core/remote.rs#L18-L133), populated from verified mounts in [container.rs](file:///workspaces/guru/src/env/container.rs#L611-L627), and integrated into clean-start prompts, `fs/read_text_file`, `:Agent add`, `Question::Keep`, `Mirror` tracking, and `:Agent reject` in [editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1154-L1180), [editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L2151-L2277), [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L188-L295), and [files.rs](file:///workspaces/guru/src/core/editor/files.rs#L885).

> [!NOTE]
> **Scope note (Phases P1–P4 & P6 implemented; Phase P5 deferred):** Phase **P5** (*"From a local project to its devcontainer"*, [agent-protection_2026-12-31.md](file:///workspaces/guru/plans/agent-protection_2026-12-31.md) §5.9 and §8 P5) is intentionally not included in `4313ab38` because it depends on phases P2 and P3 of [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md) (`Effect::FindDevcontainer` and `:Container up` reuse). Until P5 lands, `Editor::local_agent_message` ([editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L486-L505)) directs users in local folders to `:Container up` or `:Remote ssh` (and suggests `:tcd` when the current buffer is already remote), matching Risk 9 of §14.

All static, lint, documentation, doctest, release-contract, fuzz, PTY, and dependency-audit checks pass on `4313ab38` with **0 warnings**, **0 `unsafe` blocks**, **0 production `.unwrap()` / `.expect()` / `panic!`**, and **0 new dependencies** (see [§2.1](#21-mandatory-verification-commands-agentsmd-15) for full counts and sandbox environment notes).

The review found **0 Critical**, **3 High**, **1 Medium**, and **3 Low** issues:

| # | Severity | Finding |
|---|----------|---------|
| [H-1](#h-1-hostpathresolve_near-treats-dangling-symlinks-as-resolved-literal-paths-bypassing-tierrefuse-and-unresolved-mount-checks) | High | `hostpath::resolve_near` treats dangling symbolic links as resolved literal components (`resolved: true`), allowing bind mounts through dangling symlinks (such as to `~/.config/guru` before first config write or an inactive engine socket) to bypass `MountsGuruDir`, `MountsHostControl`, and `Finding::Unresolved` — and to pass with `Assessment::Allowed` (zero prompt) if the symlink sits inside the project folder |
| [H-2](#h-2-mount_findings-checks-localhost_control-with-one-way-starts_with-missing-runusereuidsystemdprivate) | High | `placement::mount_findings` checks `local.host_control` with one-way `socket.starts_with(source)` instead of `overlaps(source, socket)`, missing mounts inside the `/run/user/{euid}/systemd` directory (most critically `/run/user/{euid}/systemd/private`, which starts host processes via `systemd-run --user`) and downgrading them from `Tier::Refuse` to `Tier::Ask` |
| [H-3](#h-3-containerparse_volume-misses-podman--o-typebind-volumes-and-local-volumes-with-host-device-paths) | High | `container::parse_volume` checks only `Options.o` for `bind`/`rbind`, missing Podman's native `-o type=bind -o device=/host/path` bind volumes (which omit `"o"`), `"local"` volumes mounting a host `"device"`, and external volume-driver plugins |
| [M-1](#m-1-bind-mount-mirror-tracking-skips-unmodified-local-buffers-failed-save-ownership-agent_checktime-and-rejected-new-file-deletions) | Medium | `agent_follow_mirror` updates only *already-modified* local mirror buffers (`b.is_modified()`), leaving clean open local buffers stale after agent writes (causing stale split views, stale `fs/read_text_file` reads, and false `W11`/`W12` warnings), leaving failed-save mirrors outside `agent_changed`, skipping local mirrors in `agent_checktime`, and orphaning local mirror buffers when `:Agent reject` deletes a turn-created file |
| [L-1](#l-1-remove_stale_probes-re-opens-dir-by-path-via-stdfsread_dir-and-jobrunnerstart-relies-on-caller-side-check_shell_job) | Low | `probe::remove_stale_probes` calls `std::fs::read_dir(dir)` by path (without `O_NOFOLLOW`) after `open_own_dir(dir)` instead of `rustix::fs::Dir::read_from(&fd)`; and `pub fn JobRunner::start` / `run_captured` does not call `check_shell_job(&job)` itself |
| [L-2](#l-2-misleading-text-in-findingmountsrootorhome-display-and-questionkeep) | Low | `Finding::MountsRootOrHome` labels ancestor directories of `$HOME` (e.g. `/home`) as `"(your home directory)"`, and `Question::Keep` omits mentioning a modified local mirror when the container buffer is also modified while still saying `"(your changes are lost)"` despite undoable transactions |
| [L-3](#l-3-design-document-status-and-crate-version-ahead-of-phase-p5--020) | Low | [designs/agent-protection_2026-12-31.md](file:///workspaces/guru/designs/agent-protection_2026-12-31.md) still contains only the pre-revision design review rather than the settled design record (Q7), and [Cargo.toml](file:///workspaces/guru/Cargo.toml#L3) remains at `0.1.2` ahead of P5 / `0.2.0` |

---

## 2. Verification & Plan Compliance Matrix

### 2.1 Mandatory Verification Commands ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §15)

All checks ran on commit `4313ab38` inside the review sandbox.

| Check | Command | Result |
|-------|---------|--------|
| Formatting | `cargo fmt -- --check` | **PASS** |
| Clippy (`unwrap_used` & `expect_used` denied) | `cargo clippy --locked --all-targets --all-features -- -D warnings -D clippy::unwrap_used -D clippy::expect_used` | **PASS** (0 warnings across lib, bin, all tests, and benches) |
| Rustdoc (`-D warnings`) | `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features` | **PASS** (0 warnings) |
| Doctests | `cargo test --locked --doc --all-features` | **PASS** (`189 passed; 0 failed; 1 ignored`, including all new doctests in `core::agent::placement`, `core::remote`, `core::event`, `app::paths`, `env::agent`, and `env`) |
| Library unit tests | `INSTA_UPDATE=no cargo test --locked --lib --all-features` | **1,800 passed** / 1 sandbox-only userns failure: pre-existing `env::hostpath::tests::a_replacement_keeps_the_files_group` ([hostpath.rs](file:///workspaces/guru/src/env/hostpath.rs#L770-L799)) fails with `chgrp: EINVAL` because the sandbox user namespace maps only UID/GID `0`, leaving `own + 4242` unmapped |
| Integration test targets | `INSTA_UPDATE=no cargo test --locked --test '*' --all-features --no-fail-fast` | **97 passed** (`4` `cli`, `1` `diff_vim`, `4` `editing` incl. `editing_cases_match_vim`, `8` of `9` `env_conformance`, `2` `error_types`, `20` `file_changes`, `15` `fuzz` incl. `fuzz_container_inspect` & `fuzz_probe_output`, `13` `layering`, `1` `lsp_servers` + 3 ignored, `30` `pty` + 2 ignored, `18` ignored `remote`, `8` `remote_matrix`) / 1 sandbox-only userns failure: pre-existing `local_read_only_follows_the_users_write_access` (`tests/env_conformance.rs:170`), where userns `euid == 0` lacks `CAP_DAC_OVERRIDE` on a `0o400` file |
| Ignored live `sshd` / Podman tests | `cargo test --locked --all-features --test remote -- --ignored` | **Skipped by environment boundary:** sandbox blocks `sshd` listener startup (`sshd did not start`) and mounts `/run` read-only (`mkdir /run/libpod: read-only file system`); run on an unsandboxed devcontainer host before merging |
| Release contracts (`D34`) | `cargo test --release --locked --all-features --test release_contracts` | **PASS** (`15 passed; 0 failed`, including all 4 new agent-protection contract-fallback tests and `the_release_binary_holds_no_contract_checks`) |
| Single `crossterm` & dependency graph | `cargo tree --locked --duplicates -e normal` | **PASS** (single `crossterm v0.29.0`; 0 new dependencies) |
| Vulnerability audit | `cargo audit --no-fetch` | **PASS** (1,712 advisories, 414 dependencies, 0 vulnerabilities) |
| Production code scan (`52` touched files) | Automated scan of all non-test Rust code (including `src/testing/*`) | **PASS** (0 `unsafe`, 0 `.unwrap()`/`.expect()`, 0 new `panic!`/`todo!`/`unimplemented!`/`unreachable!`, 0 `#[allow(...)]`) |

### 2.2 Phase & Design-Review (§15) Coverage Matrix

| Phase / Review Item | Planned Scope | Status on `4313ab38` |
|---------------------|---------------|----------------------|
| **Phase P1** (`E1`–`E8`) | Non-local `AgentHost`, `AgentEnvs`, `ShellOrigin::AgentSignIn`, `check_shell_job` at every shell boundary, `tests/layering.rs` tripwire, fake-container PTY & matrix tests | **Implemented** — see [L-1](#l-1-remove_stale_probes-re-opens-dir-by-path-via-stdfsread_dir-and-jobrunnerstart-relies-on-caller-side-check_shell_job) for `JobRunner::start` self-check |
| **Phase P2** | `Environment::agent_host_facts` (fail-closed default), `EnvHandle::agent_host_facts` (`is_of` check), `Phase::Checking`, `LocalDirs`, conformance & release-contract tests | **Implemented** |
| **Phase P3** (`E9`) | `CONTROL_TAG` salted SSH control sockets, `NO_FORWARDING` on every `ssh` call, 0600 exclusive token probes, 15s timeout, startup stale-probe cleanup, `fuzz_probe_output` | **Implemented** — see [L-1](#l-1-remove_stale_probes-re-opens-dir-by-path-via-stdfsread_dir-and-jobrunnerstart-relies-on-caller-side-check_shell_job) for `remove_stale_probes` `OwnedFd` listing |
| **Phase P4** (`E10`) | Declared mounts + `local` bind volumes, `resolve_near`, `HostConfig` dialects, two-tier `Finding` assessment, container `Id`-pinned `exec` & acknowledgements, capped `Question::Host`, `fuzz_container_inspect` | **Implemented with 3 High security gaps** — see [H-1](#h-1-hostpathresolve_near-treats-dangling-symlinks-as-resolved-literal-paths-bypassing-tierrefuse-and-unresolved-mount-checks), [H-2](#h-2-mount_findings-checks-localhost_control-with-one-way-starts_with-missing-runusereuidsystemdprivate), and [H-3](#h-3-containerparse_volume-misses-podman--o-typebind-volumes-and-local-volumes-with-host-device-paths) |
| **Phase P5** | Devcontainer offer in local folders (`Effect::FindDevcontainer`, `:Container up` tab reuse, typing guard) | **Deferred** (depends on devcontainer-detection P2/P3) |
| **Phase P6** | `MountMap`, `EnvInfo::{local_path, container_path}`, bind-mount clean start, reads, `:Agent add`, `Question::Keep`, `Mirror` sync, `:Agent reject` | **Implemented with 1 Medium synchronization gap** — see [M-1](#m-1-bind-mount-mirror-tracking-skips-unmodified-local-buffers-failed-save-ownership-agent_checktime-and-rejected-new-file-deletions) and [L-2](#l-2-misleading-text-in-findingmountsrootorhome-display-and-questionkeep) |
| **Design Review §15 (`H-1`–`H-6`, `M-1`–`M-6`, `L-1`–`L-3`)** | All 15 findings incorporated into revised plan | **13 of 15 fully resolved in code** (`M-6` awaits P5; `H-3`'s symlink/host-control protections have the two edge-case bypasses in [H-1](#h-1-hostpathresolve_near-treats-dangling-symlinks-as-resolved-literal-paths-bypassing-tierrefuse-and-unresolved-mount-checks) and [H-2](#h-2-mount_findings-checks-localhost_control-with-one-way-starts_with-missing-runusereuidsystemdprivate)) |

---

## 3. Detailed Findings

### H-1: `hostpath::resolve_near` treats dangling symlinks as resolved literal paths, bypassing `Tier::Refuse` and `Unresolved` mount checks

- **Severity:** High (Security — `Tier::Refuse` and `Tier::Ask` container mount check bypass)
- **Locations:**
  - [hostpath.rs](file:///workspaces/guru/src/env/hostpath.rs#L35-L60) (`resolve_near`)
  - [container.rs](file:///workspaces/guru/src/env/container.rs#L569-L586) (`resolved_mounts`)
  - [paths.rs](file:///workspaces/guru/src/app/paths.rs#L220-L240) (`resolve_local_dirs`)
  - [placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L749-L819) (`mount_findings`)
- **Problem:**
  `resolve_near` walks `keep` from `parts.len()` down to `1` calling `std::fs::canonicalize(&prefix)`:
  ```rust
  pub(crate) fn resolve_near(path: &Path) -> (PathBuf, bool) {
      use std::path::Component;
      let parts: Vec<Component<'_>> = path.components().collect();
      for keep in (1..=parts.len()).rev() {
          let prefix: PathBuf = parts.iter().take(keep).collect();
          match std::fs::canonicalize(&prefix) {
              Ok(mut resolved) => {
                  for part in parts.iter().skip(keep) {
                      match part {
                          Component::ParentDir => {
                              resolved.pop();
                          }
                          Component::Normal(name) => resolved.push(name),
                          Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
                      }
                  }
                  return (resolved, true);
              }
              Err(e)
                  if matches!(
                      e.kind(),
                      io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                  ) => {}
              Err(_) => break,
          }
      }
      (normalized(path), false)
  }
  ```
  On Linux, `std::fs::canonicalize` calls `realpath(3)`, which fails with `io::ErrorKind::NotFound` whenever any traversed component is a **dangling symbolic link** whose target does not exist yet on the host (compare [place.rs](file:///workspaces/guru/src/acp/place.rs#L91-L97), where Review M8 C-1 noted this exact `canonicalize` behavior).

  When `prefix` at `keep` is a dangling symlink (for example, `/tmp/harmless/link -> /home/me/.config/guru` before `~/.config/guru` has been created, or `link -> /run/user/1000/podman/podman.sock` before socket activation, or `/tmp/harmless/link/config.toml` where `link -> /home/me/.config/guru` and `config.toml` does not exist yet):
  1. At `keep` covering `link`, `std::fs::canonicalize` returns `Err(NotFound)`.
  2. At `keep - 1`, `std::fs::canonicalize` succeeds on `link`'s parent directory (`/tmp/harmless`).
  3. The inner loop lexically pushes `"link"` (and `"config.toml"`) onto `resolved` **without inspecting `read_link`** and returns `("/tmp/harmless/link", true)`.

  Consequences in `mount_findings`:
  1. **`Tier::Refuse` bypassed:** `LocalDirs.config` resolves to `"/home/me/.config/guru"`, while the mount's `source` is `"/tmp/harmless/link"`. Neither `MountsGuruDir` nor `MountsHostControl` nor `MountsRootOrHome` matches, and because `resolved` is `true`, `Finding::Unresolved` is not emitted either. Once inside the container, writing through the mounted target or parent directory can populate or reach `~/.config/guru` when created.
  2. **Zero-prompt `Assessment::Allowed` bypass via project-internal symlink:** If a repository contains a dangling symlink `/home/me/src/app/.guru-link -> /home/me/.config/guru` (or `-> /run/user/1000/podman/podman.sock`) and `devcontainer.json` adds a second bind mount `"source=${localWorkspaceFolder}/.guru-link,target=/mnt/cfg,type=bind"`, `resolve_near` returns `("/home/me/src/app/.guru-link", true)`. At [placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L812), `source.starts_with(project)` (`/home/me/src/app`) is **`true`**, so `mount_findings` emits **zero findings** and `assess` returns `Assessment::Allowed` with no warning or prompt at all.

- **Recommended Fix:**
  - Before appending each remaining `Component::Normal(name)` onto `resolved`, check `rustix::fs::lstat` / `std::fs::symlink_metadata` on `resolved.join(name)`:
    - If `symlink_metadata` succeeds and `file_type().is_symlink()`, read the link target with `std::fs::read_link`, increment a hop counter (failing closed with `(normalized(path), false)` once hops exceed `MAX_SYMLINKS = 40`), combine the target with `resolved` (replacing `resolved` if absolute, joining if relative) plus any remaining tail components, and restart resolution on the new path.
    - If `symlink_metadata` fails with `NotFound` or `NotADirectory`, append the remaining lexical components cleanly (`..` popping one component).
    - If `symlink_metadata` or `read_link` fails with any other error (`PermissionDenied`, `ELOOP`, etc.), return `(normalized(path), false)` so `mount_findings` emits `Finding::Unresolved`.
  - Add unit tests in [hostpath.rs](file:///workspaces/guru/src/env/hostpath.rs#L558-L590) covering: (a) a dangling symlink pointing to `~/.config/guru`, (b) a multi-hop relative dangling symlink chain (`a -> ../b -> /home/me/.config/guru/config.toml`), and (c) a symlink loop returning `resolved == false`.

---

### H-2: `mount_findings` checks `local.host_control` with one-way `starts_with`, missing `/run/user/{euid}/systemd/private`

- **Severity:** High (Security — `Tier::Refuse` host-control socket bypass)
- **Locations:**
  - [paths.rs](file:///workspaces/guru/src/app/paths.rs#L196-L216) (`local_dirs`)
  - [placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L737-L740) (`overlaps`) and [placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L761-L781) (`mount_findings`)
- **Problem:**
  In [paths.rs](file:///workspaces/guru/src/app/paths.rs#L204) (and line 213 when `$XDG_RUNTIME_DIR` differs), `LocalDirs::host_control` includes `/run/user/{euid}/systemd`. Unlike `/var/run/docker.sock` or `/run/user/{euid}/bus`, `/run/user/{euid}/systemd` on Linux is a **directory**; the `systemd --user` manager's private control socket lives inside it at `/run/user/{euid}/systemd/private` (used by `systemctl --user` and `systemd-run --user` to spawn arbitrary host processes outside the container, even without D-Bus).

  In `mount_findings` ([placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L761-L780)):
  ```rust
  for (dir, path) in local.guru_dirs() {
      if overlaps(source, path) {
          out.push(Finding::MountsGuruDir { ... });
          refused = true;
      }
  }
  if local
      .host_control
      .iter()
      .any(|socket| socket.starts_with(source))
  {
      out.push(Finding::MountsHostControl {
          source: mount.source.clone(),
          destination: mount.destination.clone(),
      });
      refused = true;
  }
  ```
  `MountsGuruDir` uses bidirectional `overlaps(source, path)` (`source.starts_with(path) || path.starts_with(source)`), whereas `MountsHostControl` uses one-way `socket.starts_with(source)`.

  If a container bind-mounts `/run/user/1000/systemd/private` (or `/run/user/1000/systemd/notify`, or a socket inside a directory specified by `DOCKER_HOST` / `CONTAINER_HOST`):
  - `source` is `/run/user/1000/systemd/private` and `socket` is `/run/user/1000/systemd`.
  - `socket.starts_with(source)` is **`false`** (because `source` is a child *inside* `socket`, not an ancestor of `socket`).
  - `Finding::MountsHostControl` (`Tier::Refuse`) is skipped, and the mount falls through to `Finding::Socket` (`Tier::Ask`, or `Finding::HostFiles` if mounted as a subdirectory like `/run/user/1000/systemd/user.control`), allowing a host-execution control channel that plan §5.7 classifies as `Tier::Refuse` to be clicked past via `"Start anyway"`.

- **Recommended Fix:**
  - Change `.any(|socket| socket.starts_with(source))` at [placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L774) to `.any(|socket| overlaps(source, socket))` (and likewise use `overlaps(source, sock)` for `local.ssh_auth_sock` at line 793 for symmetry).
  - Add `"/run/user/1000/systemd/private"` to `engine_sockets_the_session_bus_and_user_systemd_are_refused` in [placement/tests.rs](file:///workspaces/guru/src/core/agent/placement/tests.rs#L387-L403).

---

### H-3: `container::parse_volume` misses Podman `-o type=bind` volumes and `local` volumes with host `device` paths

- **Severity:** High (Security — named-volume host mount bypass on guru's default container engine, Podman)
- **Locations:**
  - [container.rs](file:///workspaces/guru/src/env/container.rs#L521-L543) (`parse_volume`)
  - [container.rs](file:///workspaces/guru/src/env/container.rs#L1094-L1101) (`ContainerEnv::host_facts`)
- **Problem:**
  Podman (`"podman"`) is guru's default container engine ([container.rs](file:///workspaces/guru/src/env/container.rs#L114)). When a container mounts a named volume (`"Type": "volume"` in `inspect`), `ContainerEnv::host_facts` runs `<engine> volume inspect -- <name>` and parses it with `parse_volume`:
  ```rust
  pub(super) fn parse_volume(json: &str) -> Option<Option<PathBuf>> {
      let value: serde_json::Value = serde_json::from_str(json).ok()?;
      let volume = value.as_array()?.first()?;
      let driver = volume.get("Driver")?.as_str()?;
      let option = |key: &str| {
          volume
              .get("Options")
              .and_then(|options| options.get(key))
              .and_then(serde_json::Value::as_str)
      };
      let binds = option("o").is_some_and(|o| {
          o.split(',')
              .any(|part| matches!(part.trim(), "bind" | "rbind"))
      });
      match (driver, binds, option("device")) {
          ("local", true, Some(device)) if device.starts_with('/') => {
              Some(Some(PathBuf::from(device)))
          }
          // It binds something, but what is unreadable.
          ("local", true, _) => None,
          _ => Some(None),
      }
  }
  ```
  This misses two real host-backed `local` volume forms (plus non-`local` volume plugins):
  1. **Podman `-o type=bind` / `-o type=rbind` without `-o o=bind`:** Podman's `local` volume driver (`libpod/local_volume_linux.go`) accepts `podman volume create -o type=bind -o device=/home/me myvol` directly (setting `MS_BIND` from `Options.type` without requiring `Options.o`). Its `podman volume inspect` output has `"Driver": "local"` and `"Options": {"device": "/home/me", "type": "bind"}` — with **no `"o"` entry**. Because `binds` checks only `option("o")`, `binds` is `false` and `parse_volume` returns `Some(None)`, silently treating a full bind mount of `/home/me` (or `~/.config/guru` or `/run/user/1000/podman/podman.sock`) as a safe engine-managed volume.
  2. **`"local"` volumes backed by a host block device or image (`Options.device` without `bind`):** A volume created with `-o type=ext4 -o device=/dev/nvme0n1p1` (or `-o o=loop -o device=/host/disk.img`) has `"Driver": "local"` and `"Options": {"device": "/dev/nvme0n1p1", "type": "ext4"}`. `binds` is `false`, so `parse_volume` returns `Some(None)` and skips `mount_findings` instead of flagging the host path.

- **Recommended Fix:**
  - Check both `option("o")` and `option("type")` for `"bind" | "rbind"`, and treat **any** `"local"` volume that specifies `Options.device` (or non-`"none"`/`"tmpfs"` host-backed options) as mounting that `device` path (failing closed with `None` if `device` is missing or not an absolute `'/'` path):
    ```rust
    let binds = option("type").is_some_and(|t| matches!(t.trim(), "bind" | "rbind"))
        || option("o").is_some_and(|o| {
            o.split(',')
                .any(|part| matches!(part.trim(), "bind" | "rbind"))
        });
    match (driver, binds, option("device")) {
        ("local", _, Some(device)) if device.starts_with('/') => {
            Some(Some(PathBuf::from(device)))
        }
        ("local", true, _) | ("local", _, Some(_)) => None,
        ("local", false, None) => Some(None),
        // External volume driver plugins (NFS, SSHFS, etc.): fail closed or surface an Ask finding.
        _ => Some(None),
    }
    ```
  - Add unit tests in [container.rs](file:///workspaces/guru/src/env/container.rs) for `{"Driver":"local","Options":{"type":"bind","device":"/home/me"}}` and `{"Driver":"local","Options":{"type":"ext4","device":"/dev/sda1"}}`.

---

### M-1: Bind-mount mirror tracking skips unmodified local buffers, failed-save ownership, `agent_checktime`, and rejected new-file deletions

- **Severity:** Medium (Correctness / buffer coherence & spurious `W11`/`W12`/`Keep` prompts across bind mounts)
- **Locations:**
  - [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L198-L265) (`agent_changed_mirror`, `agent_follow_mirror`, `agent_mirrors_saved`)
  - [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L616-L626) (`agent_save_finished`)
  - [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L957-L971) (`agent_restore_now`) and [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L1013-L1044) (`agent_tree_operation_done`)
  - [editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1003-L1027) (`agent_checktime`) and [editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1166-L1170) (`agent_serve_read`)
- **Problem:**
  Phase P6's mirror synchronization has four related gaps when a bind-mounted file is open on this machine (`buf_local`) as well as in the container (`buf_container`):

  1. **Unmodified open local buffers are ignored by `agent_follow_mirror`:**
     `agent_follow_mirror` ([agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L209-L219)) looks up the local buffer through `self.agent_changed_mirror(location)`, which requires `b.is_modified() == true`. When `buf_local` is loaded and **clean** (`!b.is_modified()`):
     - `agent_follow_mirror` does nothing and pushes no `Mirror` entry. (This is visible in `rejecting_under_a_local_change` at [agent_tests.rs](file:///workspaces/guru/src/core/editor/agent_tests.rs#L2568-L2599), where the agent writes and saves `"ONE\n"` to `/test/a.rs`, yet `local_text(&editor)` remains stale `"one\ntwo"`.)
     - While focus stays in the agent pane or container window, any visible split showing `buf_local` continues displaying stale text (`file_touched` at [files.rs](file:///workspaces/guru/src/core/editor/files.rs#L871-L876) defers checking non-current buffers until entered).
     - Because no `Mirror` was recorded, `agent_mirror_waits(buf_local)` is `false`: under `:set noautoread`, switching to `buf_local` raises a false **`W11`** external-change prompt for the agent's own save; even with `'autoread'` on, switching to `buf_local` and typing before the async `Effect::CheckFile` round-trip completes edits the stale text and triggers a false **`W12`** conflict warning when `ServiceMessage::FileChanged` arrives.
     - If `buf_container` is unloaded (`:bdelete`), a subsequent `fs/read_text_file` falls back to `self.buffer_content(&local)` ([editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1167-L1169)) and hands the stale `buf_local` text back to the agent.
  2. **`agent_checktime` skips local mirror buffers after agent terminal commands:**
     When an agent terminal command exits, `agent_checktime` ([editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1009)) checks only buffers with `l.env == env`, leaving loaded local buffers of files inside `env`'s verified bind mounts unchecked until manually visited.
  3. **Failed saves leave `mirror.local` outside `agent_changed`:**
     When `buf_local` had unsaved user edits, the user chose `"Agent's"` on `Question::Keep`, and the disk save subsequently failed (`result.is_err()`), `agent_save_finished` ([agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L622-L625)) keeps `buf_container` in `self.agents.edits.agent_changed` so retries or `:Agent reject` recognize the buffer's text as the agent's. However, `mirror.local` now holds the agent's text with `is_modified() == true` and is **not** in `agent_changed`, so `agent_changed_mirror` treats the agent's failed write in `mirror.local` as new user edits and re-prompts `Question::Keep` / `Question::RestoreChanged`.
  4. **Rejecting a turn-created file orphans any open local mirror buffer:**
     In `agent_tree_operation_done` ([agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L1031-L1035)) (and the unsaved `LoadState::New` branch of `agent_restore_now` at lines 960–970), deleting a file created by a rejected turn removes `self.agent_buffer_of(&location)` (the container buffer) and leaves any open local buffer at `self.agent_local_name(&location)` behind (triggering `E211` or blocking `:q` if modified).

- **Recommended Fix:**
  - Introduce `agent_loaded_mirror(&self, location: &Location) -> Option<BufferId>` matching any `Loaded | New` local mirror buffer (keeping `agent_changed_mirror` specifically for `!self.agents.edits.agent_changed.contains(&mirror) && b.is_modified()`), and have `agent_follow_mirror` update `agent_loaded_mirror`. Track `mirror.local` in `agent_changed` while the save is pending/failed on an agent write or restore, removing it in `agent_mirrors_saved` once saved cleanly.
  - Extend `agent_checktime` to also emit `Effect::CheckFile` for loaded local buffers whose `info.container_path(&l.path)` is `Some(_)`.
  - In `agent_tree_operation_done` (and `agent_restore_now` for unsaved new files), remove any open `agent_local_name` buffer alongside the container buffer.

---

### L-1: `remove_stale_probes` re-opens `dir` by path via `std::fs::read_dir`, and `JobRunner::start` relies on caller-side `check_shell_job`

- **Severity:** Low (TOCTOU hardening & module-boundary defense-in-depth)
- **Locations:**
  - [probe.rs](file:///workspaces/guru/src/env/probe.rs#L115-L143) (`remove_stale_probes`)
  - [jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L56-L75) (`JobRunner::start`) and [jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L456-L480) (`run_captured`)
- **Problem:**
  1. In `remove_stale_probes` ([probe.rs](file:///workspaces/guru/src/env/probe.rs#L116-L120)), `open_own_dir(dir)` opens `fd` with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC` and verifies `stat.st_uid == own`, and lines 127 and 139 safely pass `&fd` to `statat(..., SYMLINK_NOFOLLOW)` and `unlinkat(&fd, ...)`. However, line 120 enumerates entries with `std::fs::read_dir(dir)?`, re-opening `dir` by path *without* `O_NOFOLLOW`. If `dir` is replaced with a symlink between the two opens, `std::fs::read_dir` follows it. [hostpath.rs](file:///workspaces/guru/src/env/hostpath.rs#L201) already avoids this using `rustix::fs::Dir::read_from(&fd)`.
  2. `TerminalScreen::run_shell` ([jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L733)) and `run_with_terminal` ([jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L600)) enforce `check_shell_job(job)` directly inside `app::jobs`. By contrast, `pub fn JobRunner::start` ([jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L56)) and `run_captured` ([jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L456)) rely solely on `Dispatcher::dispatch` ([dispatch.rs](file:///workspaces/guru/src/app/dispatch.rs#L979)) having checked `job` beforehand.
- **Recommended Fix:**
  - Read directory entries from `&fd` via `rustix::fs::Dir::read_from(&fd)` in `remove_stale_probes`.
  - Add `check_shell_job(&job)?;` at the start of `run_captured` (or `JobRunner::start`) so every `pub` shell execution entry point in `app::jobs` enforces `E7` independently.

---

### L-2: Misleading text in `Finding::MountsRootOrHome` `Display` and `Question::Keep`

- **Severity:** Low (Diagnostic & prompt clarity)
- **Locations:**
  - [placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L393-L407) (`Finding::Display`)
  - [editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1344-L1366) (`Editor::agent_prompt_for` `Question::Keep`)
- **Problem:**
  1. `Finding::MountsRootOrHome` triggers whenever `source == "/"` or `home.starts_with(source)` ([placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L749-L753)), which includes ancestor directories such as `/home` when `$HOME` is `/home/me` ([placement/tests.rs](file:///workspaces/guru/src/core/agent/placement/tests.rs#L341)). However, `Finding::Display` formats every non-`"/"` source as `"your home directory"`, producing `"it mounts /home (your home directory) at /host"`. Either carry a `RootOrHome` enum (`Root`, `Home`, `AboveHome`) on `Finding::MountsRootOrHome` or describe non-`"/"` mounts accurately when `source` is above `$HOME`.
  2. In `Question::Keep` ([editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1352-L1364)):
     - `let local = self.agent_local_name(&location).filter(|l| !theirs && self.agent_buffer_of(l).is_some());` suppresses mentioning the local buffer whenever *both* the container buffer and the local mirror buffer have unsaved user changes (`theirs == true`), even though choosing `"Agent's"` overwrites both buffers.
     - The `None` arm says `"take the agent's (your changes are lost)?"`, whereas `set_buffer_content` applies a single undoable transaction (`u` brings the user's changes back in the container buffer too, as [agent.md](file:///workspaces/guru/runtime/doc/agent.md#L259-L261) documents).

---

### L-3: Design document status and crate version ahead of Phase P5 / `0.2.0`

- **Severity:** Low (Documentation & release bookkeeping)
- **Locations:**
  - [designs/agent-protection_2026-12-31.md](file:///workspaces/guru/designs/agent-protection_2026-12-31.md)
  - [AGENTS.md](file:///workspaces/guru/AGENTS.md#L125)
  - [Cargo.toml](file:///workspaces/guru/Cargo.toml#L3)
- **Observation:**
  - [designs/agent-protection_2026-12-31.md](file:///workspaces/guru/designs/agent-protection_2026-12-31.md) currently holds only the pre-revision design review of the first draft of the plan, while the settled architecture and §15 review resolutions live in [plans/agent-protection_2026-12-31.md](file:///workspaces/guru/plans/agent-protection_2026-12-31.md) (which [AGENTS.md](file:///workspaces/guru/AGENTS.md#L125) links to). Before moving the feature's documents to `completed/` (plan Q7), promote or summarize the final settled design (`D42` and the `E1`–`E10` invariants) in `designs/agent-protection_2026-12-31.md` so the design record stands on its own alongside the review.
  - [Cargo.toml](file:///workspaces/guru/Cargo.toml#L3) remains at `version = "0.1.2"`; remember to bump to `0.2.0` when cutting the breaking non-local-agents release noted in plan §14 Risk 1.

---

## 4. Architecture, Error Handling, Concurrency, and Security Strengths

1. **Layered, non-bypassable non-local invariant (`E1`–`E8`, `D1`, `D2`):**
   - `AgentHost` ([placement.rs](file:///workspaces/guru/src/core/agent/placement.rs#L48-L82)) makes `EnvId::Local` unrepresentable in `Session`, `StartRequest`, and `ShellOrigin::AgentSignIn(AgentHost)`.
   - No `[agents]` configuration key or `test-util` hook weakens the rule ([config/agents.rs](file:///workspaces/guru/src/config/agents.rs#L280-L296)); end-to-end PTY tests in [pty.rs](file:///workspaces/guru/tests/pty.rs#L998-L1148) exercise the real container path via a fake engine script.
   - Helper-first `contracts` paired with release-mode `core::violation::report` fallbacks guard `AgentEnvs::resolve`, `EnvHandle::agent_host_facts`, and `check_shell_job`, all verified in `--release` by [release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs#L318-L535) with zero contract strings compiled into the release binary.
2. **TOCTOU closure between host check and execution (`R16`, `E9`, `E10`, `D11`, `D12`):**
   - Once inspected, `ContainerEnv` validates a 64-lowercase-hex-digit `Id` (`valid_id` at [container.rs](file:///workspaces/guru/src/env/container.rs#L394-L396)), passes `--` before every container id and volume name (`G24` option-injection protection at [container.rs](file:///workspaces/guru/src/env/container.rs#L1026-L1039) and [container.rs](file:///workspaces/guru/src/env/container.rs#L1125-L1127)), and drops cached inspection state via `lost()` / `is_gone()` when a container is removed or recreated under the same name.
   - Session acknowledgements (`Acknowledged { container_id, findings }`) are keyed by the 64-hex `container_id`, so recreating a container under the same name invalidates prior `"Start anyway"` approvals.
   - `SshEnv` hashes `CONTROL_TAG = b"guru-ssh-2\0"` into control socket names so pre-existing masters started without `NO_FORWARDING` are never reused, and passes all five `NO_FORWARDING` `-o` options on the CLI ahead of any `ssh_config`.
3. **Non-blocking async execution & fail-closed error handling (`R10`, `R11`, `R12`):**
   - Host checks run inside each session's background task (`Phase::Checking`) so a slow SSH probe or container engine never stalls the UI or other agent sessions ([acp/tests.rs](file:///workspaces/guru/src/acp/tests.rs#L1381-L1435)).
   - Both `ContainerEnv::host_facts` and `SshEnv::host_facts` serialize concurrent checks per connection (`Arc::ptr_eq` / `Weak::upgrade`) and cache **only** `Ok` results so transient failures retry cleanly.
   - SSH probes use `O_CREAT | O_EXCL | O_NOFOLLOW` mode `0600` files with 256-bit random tokens from `/dev/urandom` wrapped in `Zeroizing<String>`, a 15-second timeout that kills hung remote processes, strict line-count/length output validation that never echoes untrusted file contents in errors, and `spawn_blocking` RAII cleanup.
   - Terminal escape and control characters in container names, mount paths, capabilities, and security options are sanitized via `make_visible` before rendering, and `host_question_message` caps findings dynamically to fit short terminal heights while recording the full list in the session transcript.
